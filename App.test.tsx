import { expect, open, test } from "nsh/test";

const OPEN_OPTS = { platform: "macos" as const, width: 1280, height: 820 };

test("boots cleanly and renders sidebar and Studio screen", async () => {
  const app = await open("./App.tsx", OPEN_OPTS);
  expect(app.shows("id:sidebar")).toBe(true);
  expect(app.shows("id:top-bar")).toBe(true);
  expect(app.shows("id:screen-studio")).toBe(true);
  expect(app.shows("id:studio-composer")).toBe(true);
  expect(app.texts()).toContain("FlowDock");
  expect(app.texts()).toContain("Studio");
});

test("switches cleanly between all 7 screens", async () => {
  const app = await open("./App.tsx", OPEN_OPTS);

  await app.press("id:nav-queue");
  expect(app.shows("id:screen-queue")).toBe(true);

  await app.press("id:nav-library");
  expect(app.shows("id:screen-library")).toBe(true);

  await app.press("id:nav-profiles");
  expect(app.shows("id:screen-profiles")).toBe(true);

  await app.press("id:nav-browsers");
  expect(app.shows("id:screen-browsers")).toBe(true);

  await app.press("id:nav-characters");
  expect(app.shows("id:screen-characters")).toBe(true);

  await app.press("id:nav-settings");
  expect(app.shows("id:screen-settings")).toBe(true);

  await app.press("id:nav-studio");
  expect(app.shows("id:screen-studio")).toBe(true);
});

test("creates a profile via UI and persists it in Profiles list", async () => {
  const app = await open("./App.tsx", OPEN_OPTS);
  const profileName = `TestWorker-${Date.now()}`;

  await app.press("id:nav-profiles");
  expect(app.shows("id:screen-profiles")).toBe(true);

  await app.press("id:profiles-add-btn");
  await app.waitFor("id:profile-name-input");
  await app.type("id:profile-name-input", profileName);
  await app.type("id:profile-note-input", "Automated UI test worker");
  await app.press("id:profile-save-btn");

  await app.waitUntil(() => app.texts().includes(profileName), { timeout: 5000 });

  // Navigate away and back to confirm persistence
  await app.press("id:nav-studio");
  await app.press("id:nav-profiles");
  expect(app.texts()).toContain(profileName);

  // Clean up created test profile
  await app.press(`id:profile-delete-${profileName}`);
  await app.waitUntil(() => !app.texts().includes(profileName), { timeout: 5000 });
});

test("enqueues a prompt job from Studio and shows it in Queue", async () => {
  const app = await open("./App.tsx", OPEN_OPTS);
  const profileName = `StudioWorker-${Date.now()}`;
  const promptText = `Golden hour cyberpunk harbor ${Date.now()}`;

  // Pause queue first so the test job stays queued without trying to launch Chrome
  await app.press("id:nav-queue");
  const pausedInitially = app.shows("id:queue-paused-banner");
  if (!pausedInitially) {
    await app.press("id:queue-pause-btn");
    await app.waitFor("id:queue-paused-banner");
  }

  // Create a profile for the job
  await app.press("id:nav-profiles");
  await app.press("id:profiles-add-btn");
  await app.waitFor("id:profile-name-input");
  await app.type("id:profile-name-input", profileName);
  await app.press("id:profile-save-btn");
  await app.waitUntil(() => app.texts().includes(profileName), { timeout: 5000 });

  // Switch to Studio and enqueue prompt
  await app.press("id:nav-studio");
  await app.waitFor("id:studio-prompt-input");
  await app.type("id:studio-prompt-input", promptText);
  await app.press("id:studio-generate-btn");

  // Verify job shows in Queue
  await app.press("id:nav-queue");
  await app.waitUntil(() => app.texts().includes(promptText), { timeout: 5000 });
  expect(app.texts()).toContain(promptText);

  // Cancel & remove test job, restore queue state, and delete test profile
  if (app.shows(`id:queue-cancel-${promptText}`)) {
    await app.press(`id:queue-cancel-${promptText}`);
  }
  await app.waitFor(`id:queue-remove-${promptText}`);
  await app.press(`id:queue-remove-${promptText}`);
  await app.waitUntil(() => !app.texts().includes(promptText), { timeout: 5000 });

  if (!pausedInitially) {
    await app.press("id:queue-pause-btn");
    await app.waitFor("id:queue-paused-banner", { state: "gone" });
  }

  await app.press("id:nav-profiles");
  await app.press(`id:profile-delete-${profileName}`);
  await app.waitUntil(() => !app.texts().includes(profileName), { timeout: 5000 });
});

test("toggles Local API server and updates LightWatch settings", async () => {
  const app = await open("./App.tsx", OPEN_OPTS);

  await app.press("id:nav-settings");
  await app.waitFor("id:screen-settings");

  // Update wait mode to LightWatch and save
  await app.press("id:settings-wait-light");
  await app.press("id:settings-save-btn");
  await app.waitUntil(() => app.texts().includes("Settings saved"), { timeout: 5000 });

  // Toggle Local API server on and verify listening/enabled status
  const wasDisabled = app.texts().includes("Disabled");
  await app.press("id:settings-api-toggle");

  if (wasDisabled) {
    await app.waitUntil(
      () => app.texts().some((t) => t.startsWith("Listening :") || t.startsWith("Enabled :")),
      { timeout: 5000 },
    );
    expect(app.texts().some((t) => t.startsWith("Listening :") || t.startsWith("Enabled :"))).toBe(
      true,
    );
    // Cleanly toggle back off so port is freed
    await app.press("id:settings-api-toggle");
    await app.waitUntil(() => app.texts().includes("Disabled"), { timeout: 5000 });
  } else {
    await app.waitUntil(() => app.texts().includes("Disabled"), { timeout: 5000 });
    expect(app.texts()).toContain("Disabled");
  }

  // Restore wait mode to Full
  await app.press("id:settings-wait-full");
  await app.press("id:settings-save-btn");
  await app.waitUntil(() => app.texts().includes("Settings saved"), { timeout: 5000 });
});
