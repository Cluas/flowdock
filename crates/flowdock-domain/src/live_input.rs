use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveButton {
    Left,
    Middle,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseAction {
    Move,
    Down,
    Up,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LiveInput {
    Mouse {
        tab_id: String,
        action: MouseAction,
        x: f64,
        y: f64,
        button: LiveButton,
        buttons: u8,
        clicks: u8,
        modifiers: u8,
    },
    Wheel {
        tab_id: String,
        x: f64,
        y: f64,
        dx: f64,
        dy: f64,
        modifiers: u8,
    },
    Key {
        tab_id: String,
        key: String,
        modifiers: u8,
    },
    Text {
        tab_id: String,
        text: String,
    },
}

pub fn to_viewport(x_frac: f64, y_frac: f64, width: f64, height: f64) -> (f64, f64) {
    let x = ((x_frac.clamp(0.0, 1.0) * width) * 100.0).round() / 100.0;
    let y = ((y_frac.clamp(0.0, 1.0) * height) * 100.0).round() / 100.0;
    (x, y)
}
