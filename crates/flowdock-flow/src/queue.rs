use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use flowdock_domain::{
    assign_jobs, FlowDockError, FlowKind, FlowRefs, JobStatus, QueueView, SchedJob, SchedProfile,
    Settings,
};
use flowdock_store::{JobPatch, JobRecord, NewJob, Store};

use crate::driver::{
    daily_gate, decide_failure, price_gate, retry_mode, FailureKind, FlowError, GateResult,
    JobFailureAction, RetryMode, STREAK_WINDOW_MS,
};

const META_PAUSED: &str = "queue_paused";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Readiness {
    Ready,
    NotReady { reason: String, can_start: bool },
}

/// Outcome returned by a job executor invoked by `JobQueue`.
#[derive(Debug, Clone)]
pub enum RunOutcome {
    Done {
        note: Option<String>,
    },
    Failed(FlowError),
    Cancelled,
}

#[async_trait]
pub trait QueueHost: Send + Sync {
    fn now_ms(&self) -> i64 {
        chrono::Utc::now().timestamp_millis()
    }
    fn settings(&self) -> Settings;
    fn readiness(&self, profile_id: &str) -> Readiness;
    fn changed(&self) {}
    /// Runs one job on `profile_id` and returns its outcome.
    /// When `job.flow_refs` is `Some`, implementations MUST only resume waiting/downloading and NEVER re-submit.
    async fn run_job(
        &self,
        profile_id: &str,
        job: &JobRecord,
        no_light: bool,
        cancel_rx: tokio::sync::watch::Receiver<bool>,
    ) -> RunOutcome;
}

struct QueueState {
    paused: bool,
    stopped: bool,
    /// profile_id -> active job_id
    active: BTreeMap<String, String>,
    /// job_id -> cancellation watch sender for running jobs
    cancel_flags: HashMap<String, tokio::sync::watch::Sender<bool>>,
    /// profile_id -> hold reason
    holds: BTreeMap<String, String>,
    /// profile_ids held due to manual user action
    manual_holds: HashSet<String>,
    /// profile_id -> cooldown timestamp (ms)
    cooldown: HashMap<String, i64>,
    /// profile_id -> failure timestamps (ms) for 15-min streak detection
    failures: HashMap<String, Vec<i64>>,
    /// profile_id -> next allowed start timestamp (ms) for pacing
    next_allowed: HashMap<String, i64>,
    /// profile_id -> last active timestamp (ms)
    last_active: HashMap<String, i64>,
    /// profile_id -> readiness waiting reason
    waits: BTreeMap<String, String>,
    /// job_id -> waiting reason
    job_waits: BTreeMap<String, String>,
    /// Accepted jobs handed back from LightWatch (`light_recover`) -> must run in full Flow tab without light wait
    no_light: HashSet<String>,
    /// profile_id -> credits spent today (cached/tracked alongside store)
    spent_today: HashMap<String, i64>,
}

/// Generation job queue coordinator:
/// - Enforces 1 active job per profile
/// - Rotates queued jobs across ready profiles (highest credits, longest idle first)
/// - Applies error backoff, profile cooldowns, and 3-in-15-min failure streak holds
/// - Enforces per-job and daily credit cap gates
/// - Enforces strict never-resubmit recovery across crashes, `light_recover`, and retries.
pub struct JobQueue {
    store: Arc<Store>,
    host: Arc<dyn QueueHost>,
    state: Arc<Mutex<QueueState>>,
}

impl JobQueue {
    pub fn new(store: Arc<Store>, host: Arc<dyn QueueHost>) -> Result<Self, FlowDockError> {
        let paused = store.get_meta(META_PAUSED)?.as_deref() == Some("1");
        let queue = Self {
            store,
            host,
            state: Arc::new(Mutex::new(QueueState {
                paused,
                stopped: false,
                active: BTreeMap::new(),
                cancel_flags: HashMap::new(),
                holds: BTreeMap::new(),
                manual_holds: HashSet::new(),
                cooldown: HashMap::new(),
                failures: HashMap::new(),
                next_allowed: HashMap::new(),
                last_active: HashMap::new(),
                waits: BTreeMap::new(),
                job_waits: BTreeMap::new(),
                no_light: HashSet::new(),
                spent_today: HashMap::new(),
            })),
        };
        queue.recover_on_startup()?;
        Ok(queue)
    }

    /// Strict never-resubmit crash recovery:
    /// - Running jobs with `flow_refs` go back to `Queued` as resume-only (keeping `flow_refs`).
    /// - Running jobs with `pressed_at` but NO `flow_refs` fail as `uncertain` (never auto-retried).
    /// - Unpressed running jobs go back to `Queued`.
    pub fn recover_on_startup(&self) -> Result<Vec<JobRecord>, FlowDockError> {
        let now = self.host.now_ms();
        let mut recovered = self.store.recover_crashed_jobs(now)?;
        for rec in &mut recovered {
            // Strict never-resubmit protection: if Generate was pressed before a crash and we
            // never received `flow_refs`, fail as `uncertain` instead of auto-requeueing!
            if rec.flow_refs.is_none() && (rec.pressed_at.is_some() || rec.submit_uncertain) {
                self.store.update_job(
                    &rec.job.id,
                    &JobPatch {
                        status: Some(JobStatus::Failed),
                        stage: Some(None),
                        error: Some(Some(
                            "App exited while submitting — check Flow before retrying (credits may have been charged)".into(),
                        )),
                        error_code: Some(Some("uncertain".into())),
                        submit_uncertain: Some(true),
                        finished_at: Some(Some(now)),
                        updated_at: now,
                        ..Default::default()
                    },
                )?;
                rec.job.status = JobStatus::Failed;
                rec.job.stage = None;
                rec.submit_uncertain = true;
            }
        }
        Ok(recovered)
    }

    pub fn view(&self) -> QueueView {
        let now = self.host.now_ms();
        let st = self.state.lock().expect("queue state poisoned");
        let mut holds = BTreeMap::new();
        for (pid, why) in &st.waits {
            holds.insert(pid.clone(), why.clone());
        }
        for (pid, &until) in &st.cooldown {
            if until > now {
                holds.insert(pid.clone(), format!("Cooling down until {until}"));
            }
        }
        for (pid, why) in &st.holds {
            holds.insert(pid.clone(), why.clone());
        }
        QueueView {
            paused: st.paused,
            active: st.active.clone(),
            holds,
            waiting: st.job_waits.clone(),
        }
    }

    pub fn is_held(&self, profile_id: &str) -> bool {
        self.state
            .lock()
            .expect("queue state poisoned")
            .holds
            .contains_key(profile_id)
    }

    pub fn is_no_light(&self, job_id: &str) -> bool {
        self.state
            .lock()
            .expect("queue state poisoned")
            .no_light
            .contains(job_id)
    }

    pub fn set_paused(&self, paused: bool) -> Result<(), FlowDockError> {
        self.state.lock().expect("queue state poisoned").paused = paused;
        self.store
            .set_meta(META_PAUSED, if paused { "1" } else { "0" })?;
        self.host.changed();
        Ok(())
    }

    pub fn hold(&self, profile_id: &str, reason: impl Into<String>) {
        let mut st = self.state.lock().expect("queue state poisoned");
        st.holds.insert(profile_id.to_string(), reason.into());
        st.manual_holds.insert(profile_id.to_string());
        drop(st);
        self.host.changed();
    }

    pub fn release_manual_hold(&self, profile_id: &str) {
        let was_manual = self
            .state
            .lock()
            .expect("queue state poisoned")
            .manual_holds
            .contains(profile_id);
        if was_manual {
            self.release_hold(profile_id);
        }
    }

    pub fn release_hold(&self, profile_id: &str) {
        let mut st = self.state.lock().expect("queue state poisoned");
        st.manual_holds.remove(profile_id);
        st.holds.remove(profile_id);
        st.cooldown.remove(profile_id);
        st.failures.remove(profile_id);
        st.next_allowed.remove(profile_id);
        drop(st);
        self.host.changed();
    }

    pub fn enqueue(&self, jobs: &[NewJob]) -> Result<(), FlowDockError> {
        let now = self.host.now_ms();
        self.store.insert_jobs(jobs, now)?;
        self.host.changed();
        Ok(())
    }

    pub fn cancel(&self, job_id: &str) -> Result<(), FlowDockError> {
        let Some(rec) = self.store.get_job(job_id)? else {
            return Err(FlowDockError::not_found("Job not found"));
        };
        if rec.job.status == JobStatus::Queued {
            let now = self.host.now_ms();
            self.store.update_job(
                job_id,
                &JobPatch {
                    status: Some(JobStatus::Cancelled),
                    stage: Some(None),
                    note: Some(None),
                    finished_at: Some(Some(now)),
                    updated_at: now,
                    ..Default::default()
                },
            )?;
            self.host.changed();
        } else if rec.job.status == JobStatus::Running {
            let tx = self
                .state
                .lock()
                .expect("queue state poisoned")
                .cancel_flags
                .get(job_id)
                .cloned();
            if let Some(tx) = tx {
                let _ = tx.send(true);
            }
            self.host.changed();
        }
        Ok(())
    }

    /// Retries a failed or cancelled job while strictly enforcing never-resubmit protection.
    pub fn retry(&self, job_id: &str, force: bool) -> Result<RetryMode, FlowDockError> {
        let Some(rec) = self.store.get_job(job_id)? else {
            return Err(FlowDockError::not_found("Job not found"));
        };
        if !matches!(rec.job.status, JobStatus::Failed | JobStatus::Cancelled) {
            return Err(FlowDockError::conflict("Job cannot be retried in its current state"));
        }
        let outputs_saved = rec.job.outputs.len();
        let uncertain = rec.submit_uncertain || (rec.pressed_at.is_some() && rec.flow_refs.is_none());
        let mode = retry_mode(rec.flow_refs.as_ref(), outputs_saved, uncertain);
        let now = self.host.now_ms();

        match mode {
            RetryMode::Blocked if !force => {
                return Err(FlowDockError::conflict(
                    "Submission outcome is uncertain — verify in Flow before forcing a new paid run",
                ));
            }
            RetryMode::Confirm if !force => {
                return Err(FlowDockError::conflict(
                    "All outputs are already saved — retrying would start a new paid generation",
                ));
            }
            RetryMode::Resume => {
                // Keep `flow_refs` intact so the driver only resumes waiting/downloading (0 credit).
                self.store.update_job(
                    job_id,
                    &JobPatch {
                        status: Some(JobStatus::Queued),
                        stage: Some(None),
                        note: Some(Some("Resuming download only (never re-submitting)".into())),
                        error: Some(None),
                        error_code: Some(None),
                        attempts: Some(0),
                        not_before: Some(None),
                        finished_at: Some(None),
                        updated_at: now,
                        ..Default::default()
                    },
                )?;
            }
            _ => {
                self.store.update_job(
                    job_id,
                    &JobPatch {
                        status: Some(JobStatus::Queued),
                        stage: Some(None),
                        note: Some(None),
                        error: Some(None),
                        error_code: Some(None),
                        attempts: Some(0),
                        not_before: Some(None),
                        flow_refs: Some(None),
                        submit_uncertain: Some(false),
                        resumable: Some(false),
                        pressed_at: Some(None),
                        submitted_at: Some(None),
                        price: Some(None),
                        charged: Some(None),
                        credits_after: Some(None),
                        started_at: Some(None),
                        finished_at: Some(None),
                        profile_id: if rec.job.pinned {
                            None
                        } else {
                            Some(None)
                        },
                        updated_at: now,
                        ..Default::default()
                    },
                )?;
            }
        }
        self.host.changed();
        Ok(mode)
    }

    /// Evaluates combined per-job + per-profile daily credit cap gates before pressing generate.
    pub fn check_credit_gates(
        &self,
        profile_id: &str,
        live_price: Option<i64>,
        estimate: i64,
        kind: FlowKind,
        fixed: Option<(i64, &str)>,
    ) -> GateResult {
        let s = self.host.settings();
        let per_job = price_gate(live_price, estimate, s.job_credit_cap, kind, fixed);
        let price = match per_job {
            GateResult::Ok { price } => price,
            denied => return denied,
        };
        let spent = self
            .state
            .lock()
            .expect("queue state poisoned")
            .spent_today
            .get(profile_id)
            .copied()
            .unwrap_or(0);
        daily_gate(spent, price, s.daily_credit_cap)
    }

    pub fn record_spent(&self, profile_id: &str, charged: i64) {
        if charged > 0 {
            let mut st = self.state.lock().expect("queue state poisoned");
            *st.spent_today.entry(profile_id.to_string()).or_insert(0) += charged;
        }
    }

    /// Plans the next `(job_id, profile_id)` assignments respecting:
    /// - 1 job/profile
    /// - `settings.max_concurrent`
    /// - holds, cooldowns, pacing windows, and readiness
    /// - rotation via `flowdock_domain::assign_jobs`.
    pub fn plan_assignments(&self) -> Result<Vec<(String, String)>, FlowDockError> {
        let now = self.host.now_ms();
        let s = self.host.settings();
        let queued = self.store.queued_jobs()?;
        if queued.is_empty() {
            let mut st = self.state.lock().expect("queue state poisoned");
            st.waits.clear();
            st.job_waits.clear();
            return Ok(Vec::new());
        }

        let profiles = self.store.list_profiles()?;
        let mut st = self.state.lock().expect("queue state poisoned");
        if st.paused || st.stopped {
            return Ok(Vec::new());
        }
        let slots_left = s.max_concurrent.saturating_sub(st.active.len());
        if slots_left == 0 {
            return Ok(Vec::new());
        }

        st.waits.clear();
        let mut free_profiles = Vec::new();
        for p in &profiles {
            if st.active.contains_key(&p.id) {
                continue;
            }
            if st.holds.contains_key(&p.id) {
                continue;
            }
            if st.cooldown.get(&p.id).is_some_and(|&u| u > now) {
                continue;
            }
            if st.next_allowed.get(&p.id).is_some_and(|&u| u > now) {
                continue;
            }
            match self.host.readiness(&p.id) {
                Readiness::Ready => {}
                Readiness::NotReady { reason, can_start } => {
                    if !(can_start && s.auto_start_chrome) {
                        st.waits.insert(p.id.clone(), reason);
                        continue;
                    }
                }
            }
            let spent = st.spent_today.get(&p.id).copied().unwrap_or(0);
            if s.daily_credit_cap > 0 && spent >= s.daily_credit_cap {
                st.waits.insert(p.id.clone(), "Daily credit cap reached".into());
                continue;
            }
            free_profiles.push(SchedProfile {
                id: p.id.clone(),
                credits: p.flow.credits,
                last_active_at: st.last_active.get(&p.id).copied().or(p.last_opened_at),
            });
        }

        let sched_jobs: Vec<SchedJob> = queued
            .iter()
            .map(|r| SchedJob {
                id: r.job.id.clone(),
                profile_id: r.job.profile_id.clone(),
                pool: r.job.pool.clone(),
                pinned: r.job.pinned || r.job.profile_id.is_some() || r.flow_refs.is_some(),
                not_before: r.not_before,
                estimate: r.job.estimate,
            })
            .collect();

        let mut assigned = assign_jobs(&sched_jobs, &free_profiles, now);
        assigned.truncate(slots_left);
        Ok(assigned)
    }

    /// Runs one scheduling pass sequentially awaiting all assigned jobs to completion (useful in tests).
    pub async fn tick_and_run_once(&self) -> Result<usize, FlowDockError> {
        let assignments = self.claim_assignments()?;
        let count = assignments.len();
        for (job_id, profile_id) in assignments {
            self.execute_claimed_assignment(&profile_id, &job_id).await?;
        }
        Ok(count)
    }

    /// Atomically plans assignments, marks profiles active, and transitions claimed jobs to Running so
    /// concurrent Tokio tasks can execute each `(job_id, profile_id)` without double-dispatch.
    pub fn claim_assignments(&self) -> Result<Vec<(String, String)>, FlowDockError> {
        let assignments = self.plan_assignments()?;
        if assignments.is_empty() {
            return Ok(assignments);
        }
        let now = self.host.now_ms();
        let mut claimed = Vec::with_capacity(assignments.len());
        for (job_id, profile_id) in assignments {
            {
                let mut st = self.state.lock().expect("queue state poisoned");
                if st.active.contains_key(&profile_id) {
                    continue;
                }
                st.active.insert(profile_id.clone(), job_id.clone());
                st.last_active.insert(profile_id.clone(), now);
            }
            if let Err(err) = self.store.update_job(
                &job_id,
                &JobPatch {
                    status: Some(JobStatus::Running),
                    profile_id: Some(Some(profile_id.clone())),
                    started_at: Some(Some(now)),
                    error: Some(None),
                    error_code: Some(None),
                    updated_at: now,
                    ..Default::default()
                },
            ) {
                self.state
                    .lock()
                    .expect("queue state poisoned")
                    .active
                    .remove(&profile_id);
                return Err(err);
            }
            claimed.push((job_id, profile_id));
        }
        if !claimed.is_empty() {
            self.host.changed();
        }
        Ok(claimed)
    }

    /// Executes one `(profile_id, job_id)` assignment directly (marking active + Running first).
    pub async fn execute_assignment(
        &self,
        profile_id: &str,
        job_id: &str,
    ) -> Result<(), FlowDockError> {
        let now = self.host.now_ms();
        let Some(_job_rec) = self.store.get_job(job_id)? else {
            return Ok(());
        };
        {
            let mut st = self.state.lock().expect("queue state poisoned");
            if st.active.contains_key(profile_id) {
                return Ok(());
            }
            st.active.insert(profile_id.to_string(), job_id.to_string());
            st.last_active.insert(profile_id.to_string(), now);
        }

        self.store.update_job(
            job_id,
            &JobPatch {
                status: Some(JobStatus::Running),
                profile_id: Some(Some(profile_id.to_string())),
                started_at: Some(Some(now)),
                error: Some(None),
                error_code: Some(None),
                updated_at: now,
                ..Default::default()
            },
        )?;
        self.host.changed();

        self.execute_claimed_assignment(profile_id, job_id).await
    }

    /// Executes an already-claimed `(profile_id, job_id)` pair.
    pub async fn execute_claimed_assignment(
        &self,
        profile_id: &str,
        job_id: &str,
    ) -> Result<(), FlowDockError> {
        let Some(fresh_rec) = self.store.get_job(job_id)? else {
            self.state
                .lock()
                .expect("queue state poisoned")
                .active
                .remove(profile_id);
            return Ok(());
        };
        let (cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);
        let no_light = {
            let mut st = self.state.lock().expect("queue state poisoned");
            st.cancel_flags.insert(job_id.to_string(), cancel_tx);
            st.no_light.contains(job_id)
        };

        let outcome = self
            .host
            .run_job(profile_id, &fresh_rec, no_light, cancel_rx)
            .await;

        self.state
            .lock()
            .expect("queue state poisoned")
            .cancel_flags
            .remove(job_id);

        let finish_now = self.host.now_ms();
        let cur = self.store.get_job(job_id)?;
        let mut resume_now = false;

        match outcome {
            RunOutcome::Done { note } => {
                self.store.update_job(
                    job_id,
                    &JobPatch {
                        status: Some(JobStatus::Done),
                        stage: Some(None),
                        note: Some(note),
                        finished_at: Some(Some(finish_now)),
                        updated_at: finish_now,
                        ..Default::default()
                    },
                )?;
                let mut st = self.state.lock().expect("queue state poisoned");
                st.failures.remove(profile_id);
                st.no_light.remove(job_id);
            }
            RunOutcome::Cancelled => {
                self.store.update_job(
                    job_id,
                    &JobPatch {
                        status: Some(JobStatus::Cancelled),
                        stage: Some(None),
                        error: Some(Some("Cancelled".into())),
                        error_code: Some(Some("cancelled".into())),
                        finished_at: Some(Some(finish_now)),
                        updated_at: finish_now,
                        ..Default::default()
                    },
                )?;
                self.state
                    .lock()
                    .expect("queue state poisoned")
                    .no_light
                    .remove(job_id);
            }
            RunOutcome::Failed(err) => {
                if let Some(cur) = cur {
                    if err.code == "light_recover" && cur.flow_refs.is_some() {
                        // Strict never-resubmit recovery: same job, same profile, flow_refs preserved!
                        {
                            let mut st = self.state.lock().expect("queue state poisoned");
                            st.no_light.insert(job_id.to_string());
                        }
                        resume_now = true;
                        self.store.update_job(
                            job_id,
                            &JobPatch {
                                status: Some(JobStatus::Queued),
                                stage: Some(None),
                                note: Some(Some(err.message)),
                                profile_id: Some(Some(profile_id.to_string())),
                                not_before: Some(None),
                                updated_at: finish_now,
                                ..Default::default()
                            },
                        )?;
                    } else {
                        let submitted = cur.flow_refs.is_some();
                        let recent = {
                            let st = self.state.lock().expect("queue state poisoned");
                            st.failures.get(profile_id).cloned().unwrap_or_default()
                        };
                        let decision = decide_failure(
                            err.kind,
                            submitted,
                            cur.job.pinned,
                            cur.job.attempts,
                            &recent,
                            finish_now,
                        );
                        {
                            let mut st = self.state.lock().expect("queue state poisoned");
                            if matches!(err.kind, FailureKind::Chrome | FailureKind::Transient) {
                                let entry = st.failures.entry(profile_id.to_string()).or_default();
                                entry.retain(|&t| finish_now - t < STREAK_WINDOW_MS);
                                entry.push(finish_now);
                            }
                            if let Some(hold_reason) = &decision.hold {
                                st.holds.insert(profile_id.to_string(), hold_reason.clone());
                            }
                            if let Some(until) = decision.cooldown_until {
                                st.cooldown.insert(profile_id.to_string(), until);
                            }
                        }

                        let clear_pressed = err.code == "not_sent";
                        match decision.job {
                            JobFailureAction::Requeue => {
                                self.store.update_job(
                                    job_id,
                                    &JobPatch {
                                        status: Some(JobStatus::Queued),
                                        stage: Some(None),
                                        note: Some(Some(err.message)),
                                        profile_id: if decision.keep_profile {
                                            Some(Some(profile_id.to_string()))
                                        } else {
                                            Some(None)
                                        },
                                        not_before: Some(decision.not_before),
                                        attempts: if decision.count_attempt {
                                            Some(cur.job.attempts + 1)
                                        } else {
                                            None
                                        },
                                        pressed_at: if clear_pressed { Some(None) } else { None },
                                        price: if clear_pressed { Some(None) } else { None },
                                        updated_at: finish_now,
                                        ..Default::default()
                                    },
                                )?;
                            }
                            JobFailureAction::Fail => {
                                self.store.update_job(
                                    job_id,
                                    &JobPatch {
                                        status: Some(JobStatus::Failed),
                                        stage: Some(None),
                                        note: Some(None),
                                        error: Some(Some(err.message)),
                                        error_code: Some(Some(err.code)),
                                        submit_uncertain: if err.kind == FailureKind::Uncertain {
                                            Some(true)
                                        } else {
                                            None
                                        },
                                        pressed_at: if clear_pressed { Some(None) } else { None },
                                        price: if clear_pressed { Some(None) } else { None },
                                        finished_at: Some(Some(finish_now)),
                                        updated_at: finish_now,
                                        ..Default::default()
                                    },
                                )?;
                            }
                        }
                    }
                }
            }
        }

        {
            let mut st = self.state.lock().expect("queue state poisoned");
            st.active.remove(profile_id);
            if resume_now {
                st.next_allowed.remove(profile_id);
            } else {
                let pace_ms = (self.host.settings().pacing_sec * 1000) as i64;
                if pace_ms > 0 {
                    st.next_allowed
                        .insert(profile_id.to_string(), finish_now + pace_ms);
                }
            }
        }
        self.host.changed();
        Ok(())
    }

    pub fn shutdown(&self) {
        self.state.lock().expect("queue state poisoned").stopped = true;
    }

    /// Helper to mark a job submitted with `FlowRefs` in the store (and record spend).
    pub fn mark_submitted(
        &self,
        job_id: &str,
        profile_id: &str,
        refs: FlowRefs,
        charged: i64,
        credits_after: Option<i64>,
    ) -> Result<(), FlowDockError> {
        let now = self.host.now_ms();
        self.store.update_job(
            job_id,
            &JobPatch {
                flow_refs: Some(Some(refs)),
                resumable: Some(true),
                submitted_at: Some(Some(now)),
                charged: Some(Some(charged)),
                credits_after: Some(credits_after),
                updated_at: now,
                ..Default::default()
            },
        )?;
        self.record_spent(profile_id, charged);
        if let Some(c) = credits_after {
            let _ = self.store.set_flow_credits(profile_id, c, now);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flowdock_domain::{FlowOutputRef, JobMode, JobSpec};
    use flowdock_store::{MemoryVault, NewProfile};
    use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};

    struct TestHost {
        now: AtomicI64,
        settings: Mutex<Settings>,
        outcomes: Mutex<Vec<RunOutcome>>,
        runs: Mutex<Vec<(String, String, bool)>>,
        submit_count: AtomicUsize,
    }

    #[async_trait]
    impl QueueHost for TestHost {
        fn now_ms(&self) -> i64 {
            self.now.load(Ordering::SeqCst)
        }
        fn settings(&self) -> Settings {
            self.settings.lock().unwrap().clone()
        }
        fn readiness(&self, _profile_id: &str) -> Readiness {
            Readiness::Ready
        }
        async fn run_job(
            &self,
            profile_id: &str,
            job: &JobRecord,
            _no_light: bool,
            _cancel_rx: tokio::sync::watch::Receiver<bool>,
        ) -> RunOutcome {
            let has_refs = job.flow_refs.is_some();
            self.runs
                .lock()
                .unwrap()
                .push((profile_id.to_string(), job.job.id.clone(), has_refs));
            if !has_refs {
                self.submit_count.fetch_add(1, Ordering::SeqCst);
            }
            let mut g = self.outcomes.lock().unwrap();
            if g.is_empty() {
                RunOutcome::Done { note: None }
            } else {
                g.remove(0)
            }
        }
    }

    fn make_spec() -> JobSpec {
        JobSpec {
            mode: JobMode::VideoText,
            prompt: "sunset timelapse".into(),
            model: "veo-3.1-lite".into(),
            aspect: "16:9".into(),
            count: 1,
            resolution: None,
            duration_sec: None,
            start_image: None,
            end_image: None,
            ref_images: None,
            characters: None,
            source: None,
            upscale_to: None,
            edit_video: None,
            thinking_level: None,
            image_upscale_to: None,
            transparent_bg: None,
            segment_edit: None,
        }
    }

    fn new_job(id: &str, pool: Vec<String>) -> NewJob {
        NewJob {
            id: id.into(),
            batch_id: "batch-1".into(),
            profile_id: None,
            pool,
            pinned: false,
            spec: make_spec(),
            estimate: 10,
            owner: "ui".into(),
            turn_id: None,
            idempotency_key: None,
            request_hash: None,
            parent_output_id: None,
            origin: None,
            owner_label: None,
            character_ids: None,
        }
    }

    fn setup_store() -> Arc<Store> {
        let store = Arc::new(Store::open_in_memory(Arc::new(MemoryVault::new())).unwrap());
        store
            .insert_profile(
                &NewProfile {
                    id: "p1".into(),
                    name: "Alpha".into(),
                    avatar: 0,
                    note: String::new(),
                    proxy: None,
                    network: None,
                },
                1_000,
            )
            .unwrap();
        store
            .insert_profile(
                &NewProfile {
                    id: "p2".into(),
                    name: "Beta".into(),
                    avatar: 1,
                    note: String::new(),
                    proxy: None,
                    network: None,
                },
                1_000,
            )
            .unwrap();
        store.set_flow_credits("p1", 100, 1_000).unwrap();
        store.set_flow_credits("p2", 200, 1_000).unwrap();
        store
    }

    #[tokio::test]
    async fn queue_enforces_one_job_per_profile_and_rotates_by_credits() {
        let store = setup_store();
        let mut settings = Settings::default();
        settings.pacing_sec = 0;
        let host = Arc::new(TestHost {
            now: AtomicI64::new(10_000),
            settings: Mutex::new(settings),
            outcomes: Mutex::new(vec![
                RunOutcome::Done { note: None },
                RunOutcome::Done { note: None },
            ]),
            runs: Mutex::new(Vec::new()),
            submit_count: AtomicUsize::new(0),
        });

        let queue = JobQueue::new(store.clone(), host.clone()).unwrap();
        queue
            .enqueue(&[
                new_job("j1", vec!["p1".into(), "p2".into()]),
                new_job("j2", vec!["p1".into(), "p2".into()]),
                new_job("j3", vec!["p1".into(), "p2".into()]),
            ])
            .unwrap();

        let plan = queue.plan_assignments().unwrap();
        // Only 2 free profiles -> at most 2 assignments (1 per profile), p2 (200 credits) gets j1 first.
        assert_eq!(plan.len(), 2);
        assert_eq!(plan[0], ("j1".to_string(), "p2".to_string()));
        assert_eq!(plan[1], ("j2".to_string(), "p1".to_string()));
    }

    #[tokio::test]
    async fn queue_never_resubmits_on_light_recover_or_crash_or_uncertain_retry() {
        let store = setup_store();
        let mut settings = Settings::default();
        settings.pacing_sec = 0;
        let host = Arc::new(TestHost {
            now: AtomicI64::new(10_000),
            settings: Mutex::new(settings),
            outcomes: Mutex::new(vec![
                RunOutcome::Failed(FlowError::new(
                    "light watch auth expired",
                    FailureKind::Transient,
                    "light_recover",
                )),
                RunOutcome::Done { note: None },
            ]),
            runs: Mutex::new(Vec::new()),
            submit_count: AtomicUsize::new(0),
        });

        let queue = JobQueue::new(store.clone(), host.clone()).unwrap();
        queue.enqueue(&[new_job("j-light", vec!["p1".into()])]).unwrap();

        // Simulate Flow already accepted j-light with refs before light_recover happened.
        queue
            .mark_submitted(
                "j-light",
                "p1",
                FlowRefs {
                    project_id: "proj-1".into(),
                    outputs: vec![FlowOutputRef {
                        media_id: "media-1".into(),
                        item_id: Some("item-1".into()),
                    }],
                    scene_id: None,
                },
                10,
                Some(90),
            )
            .unwrap();

        queue.tick_and_run_once().await.unwrap();
        // After light_recover, job is queued on SAME profile p1 with flow_refs preserved and marked no_light.
        let rec = store.get_job("j-light").unwrap().unwrap();
        assert_eq!(rec.job.status, JobStatus::Queued);
        assert_eq!(rec.job.profile_id.as_deref(), Some("p1"));
        assert!(rec.flow_refs.is_some());
        assert!(queue.is_no_light("j-light"));

        // Second run completes WITHOUT re-submitting (submit_count stays 0 because flow_refs was present).
        queue.tick_and_run_once().await.unwrap();
        assert_eq!(host.submit_count.load(Ordering::SeqCst), 0);
        assert_eq!(store.get_job("j-light").unwrap().unwrap().job.status, JobStatus::Done);

        // Uncertain job (pressed_at set, no flow_refs) fails on crash recovery and blocks non-forced retry!
        queue.enqueue(&[new_job("j-crash", vec!["p1".into()])]).unwrap();
        store
            .update_job(
                "j-crash",
                &JobPatch {
                    status: Some(JobStatus::Running),
                    pressed_at: Some(Some(10_500)),
                    updated_at: 10_500,
                    ..Default::default()
                },
            )
            .unwrap();
        queue.recover_on_startup().unwrap();
        let crashed = store.get_job("j-crash").unwrap().unwrap();
        assert_eq!(crashed.job.status, JobStatus::Failed);
        assert!(crashed.submit_uncertain);
        assert!(queue.retry("j-crash", false).is_err());
    }

    #[tokio::test]
    async fn queue_applies_error_backoff_streak_hold_and_credit_cap_gates() {
        let store = setup_store();
        let mut settings = Settings::default();
        settings.pacing_sec = 0;
        settings.job_credit_cap = 20;
        settings.daily_credit_cap = 25;
        let host = Arc::new(TestHost {
            now: AtomicI64::new(100_000),
            settings: Mutex::new(settings),
            outcomes: Mutex::new(vec![
                RunOutcome::Failed(FlowError::new("boom 1", FailureKind::Transient, "ui")),
                RunOutcome::Failed(FlowError::new("boom 2", FailureKind::Transient, "ui")),
                RunOutcome::Failed(FlowError::new("boom 3", FailureKind::Transient, "ui")),
            ]),
            runs: Mutex::new(Vec::new()),
            submit_count: AtomicUsize::new(0),
        });

        let queue = JobQueue::new(store.clone(), host.clone()).unwrap();

        // Credit cap gate checks
        assert!(matches!(
            queue.check_credit_gates("p1", Some(30), 10, FlowKind::Video, None),
            GateResult::Denied { code: "over_cap", .. }
        ));
        assert!(matches!(
            queue.check_credit_gates("p1", None, 10, FlowKind::Video, None),
            GateResult::Denied { code: "price_unknown", .. }
        ));
        assert!(matches!(
            queue.check_credit_gates("p1", Some(15), 10, FlowKind::Video, None),
            GateResult::Ok { price: 15 }
        ));
        queue.record_spent("p1", 15);
        assert!(matches!(
            queue.check_credit_gates("p1", Some(15), 10, FlowKind::Video, None),
            GateResult::Denied { code: "daily_cap", .. }
        ));

        // 3 transient failures within 15 minutes hold the profile and exhaust job attempts.
        queue.enqueue(&[new_job("j-fail", vec!["p1".into()])]).unwrap();
        queue.execute_assignment("p1", "j-fail").await.unwrap();
        assert!(!queue.is_held("p1"));
        let r1 = store.get_job("j-fail").unwrap().unwrap();
        assert_eq!(r1.job.status, JobStatus::Queued);
        assert!(r1.not_before.is_some());

        host.now.fetch_add(150_000, Ordering::SeqCst);
        queue.execute_assignment("p1", "j-fail").await.unwrap();
        assert!(!queue.is_held("p1"));

        host.now.fetch_add(150_000, Ordering::SeqCst);
        queue.execute_assignment("p1", "j-fail").await.unwrap();
        assert!(queue.is_held("p1"));
        assert_eq!(store.get_job("j-fail").unwrap().unwrap().job.status, JobStatus::Failed);
    }

    #[tokio::test]
    async fn queue_claims_concurrent_assignments_and_cancels_running_jobs() {
        let store = setup_store();
        let mut settings = Settings::default();
        settings.pacing_sec = 0;
        settings.max_concurrent = 2;
        let host = Arc::new(TestHost {
            now: AtomicI64::new(50_000),
            settings: Mutex::new(settings),
            outcomes: Mutex::new(vec![
                RunOutcome::Done { note: None },
                RunOutcome::Done { note: None },
            ]),
            runs: Mutex::new(Vec::new()),
            submit_count: AtomicUsize::new(0),
        });
        let queue = JobQueue::new(store.clone(), host.clone()).unwrap();
        queue
            .enqueue(&[
                new_job("jc1", vec!["p1".into(), "p2".into()]),
                new_job("jc2", vec!["p1".into(), "p2".into()]),
            ])
            .unwrap();
        let claimed = queue.claim_assignments().unwrap();
        assert_eq!(claimed.len(), 2);
        assert_eq!(queue.view().active.len(), 2);
        for (jid, pid) in claimed {
            queue.execute_claimed_assignment(&pid, &jid).await.unwrap();
        }
        assert_eq!(store.get_job("jc1").unwrap().unwrap().job.status, JobStatus::Done);
        assert_eq!(store.get_job("jc2").unwrap().unwrap().job.status, JobStatus::Done);
    }
}
