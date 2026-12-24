//! Claude's computer use, for the friend's PC.
//!
//! The actions have the names and fields of Anthropic's own computer use
//! tool, which Claude is trained on. Several run in one go, because each round
//! trip to Claude costs seconds and each one to the friend's PC only
//! milliseconds. The first failure stops the rest.

use std::time::Duration;

use deskside_core::protocol::{Button, InputAction};
use schema::{SCROLL_NOTCHES, WAIT_SECONDS};
use serde::Deserialize;
use serde_json::{Value, json};

mod schema {
    pub const SCROLL_NOTCHES: i32 = 50;
    pub const WAIT_SECONDS: f64 = 60.0;
}

/// More than this in one go would run too long without looking.
pub const MOST: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Name {
    Screenshot,
    Zoom,
    LeftClick,
    RightClick,
    MiddleClick,
    DoubleClick,
    TripleClick,
    LeftClickDrag,
    MouseMove,
    LeftMouseDown,
    LeftMouseUp,
    CursorPosition,
    Scroll,
    Type,
    Key,
    HoldKey,
    Wait,
}

pub const NAMES: [&str; 17] = [
    "screenshot",
    "zoom",
    "left_click",
    "right_click",
    "middle_click",
    "double_click",
    "triple_click",
    "left_click_drag",
    "mouse_move",
    "left_mouse_down",
    "left_mouse_up",
    "cursor_position",
    "scroll",
    "type",
    "key",
    "hold_key",
    "wait",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Up,
    Down,
    Left,
    Right,
}

/// One action as Claude writes it.
#[derive(Debug, Clone, Deserialize)]
pub struct Action {
    pub action: Name,
    pub coordinate: Option<[f64; 2]>,
    pub start_coordinate: Option<[f64; 2]>,
    pub region: Option<[f64; 4]>,
    pub text: Option<String>,
    pub scroll_direction: Option<Direction>,
    pub scroll_amount: Option<i32>,
    pub duration: Option<f64>,
    pub repeat: Option<u8>,
}

/// What to do about one action.
#[derive(Debug, PartialEq)]
pub enum Step {
    /// These go to the friend's PC, in order.
    Do(Vec<InputAction>),
    Look,
    /// A part of the screen, as corners in the last picture's pixels.
    Zoom([f64; 4]),
    Where,
    Wait(Duration),
}

/// Turns an action into steps. `place` changes the picture's pixels into the
/// screen's, and `here` is where the mouse was left.
pub fn plan(
    action: &Action,
    place: &dyn Fn([f64; 2]) -> Result<(i32, i32), String>,
    here: Option<(i32, i32)>,
) -> Result<Step, String> {
    let at = |point: Option<[f64; 2]>| match point {
        Some(point) => place(point),
        None => here.ok_or_else(|| "give a coordinate; the mouse has not been moved yet".to_owned()),
    };
    let held = || -> Vec<String> {
        let keys = action.text.as_deref().unwrap_or("");
        let names = keys.split('+').map(str::trim).filter(|k| !k.is_empty());
        names.map(str::to_owned).collect()
    };
    let text = || {
        let text = action.text.clone().filter(|t| !t.is_empty());
        text.ok_or_else(|| "this action needs text".to_owned())
    };
    let click = |button, count| -> Result<Step, String> {
        let (x, y) = at(action.coordinate)?;
        Ok(Step::Do(vec![InputAction::Click {
            x,
            y,
            button,
            count,
            modifiers: held(),
        }]))
    };
    let seconds = |most: f64| {
        let wanted = action.duration.filter(|d| d.is_finite());
        wanted
            .map(|d| d.clamp(0.0, most))
            .ok_or_else(|| "this action needs a duration in seconds".to_owned())
    };
    match action.action {
        Name::Screenshot => Ok(Step::Look),
        Name::Zoom => action
            .region
            .map(Step::Zoom)
            .ok_or_else(|| "zoom needs a region: [x0, y0, x1, y1]".to_owned()),
        Name::LeftClick => click(Button::Left, 1),
        Name::RightClick => click(Button::Right, 1),
        Name::MiddleClick => click(Button::Middle, 1),
        Name::DoubleClick => click(Button::Left, 2),
        Name::TripleClick => click(Button::Left, 3),
        Name::LeftClickDrag => Ok(Step::Do(vec![InputAction::Drag {
            from: at(action.start_coordinate)?.into(),
            to: place(action.coordinate.ok_or("a drag needs a coordinate to end at")?)?.into(),
            modifiers: held(),
        }])),
        Name::MouseMove => {
            let (x, y) = place(action.coordinate.ok_or("mouse_move needs a coordinate")?)?;
            Ok(Step::Do(vec![InputAction::Move { x, y }]))
        }
        Name::LeftMouseDown => Ok(Step::Do(vec![InputAction::Press])),
        Name::LeftMouseUp => Ok(Step::Do(vec![InputAction::LetGo])),
        Name::CursorPosition => Ok(Step::Where),
        Name::Scroll => {
            let (x, y) = at(action.coordinate)?;
            let amount = action.scroll_amount.unwrap_or(3).clamp(0, SCROLL_NOTCHES);
            let (down, right) = match action.scroll_direction.ok_or("scroll needs a scroll_direction")? {
                Direction::Up => (-amount, 0),
                Direction::Down => (amount, 0),
                Direction::Left => (0, -amount),
                Direction::Right => (0, amount),
            };
            Ok(Step::Do(vec![InputAction::Scroll {
                x,
                y,
                modifiers: held(),
                down,
                right,
            }]))
        }
        Name::Type => Ok(Step::Do(vec![InputAction::Type { text: text()? }])),
        Name::Key => {
            let repeat = action.repeat.unwrap_or(1).clamp(1, 100);
            // Several combinations may follow each other: "ctrl+a Delete".
            let text = text()?;
            let combinations: Vec<&str> = match text.trim() {
                "" => vec!["space"],
                keys => keys.split_whitespace().collect(),
            };
            Ok(Step::Do(
                (0..if combinations.len() > 1 { repeat } else { 1 })
                    .flat_map(|_| combinations.iter())
                    .map(|keys| InputAction::Key {
                        keys: (*keys).to_owned(),
                        repeat: if combinations.len() > 1 { 1 } else { repeat },
                    })
                    .collect(),
            ))
        }
        Name::HoldKey => {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "between 0 and 30,000"
            )]
            let milliseconds = (seconds(30.0)? * 1_000.0) as u32;
            Ok(Step::Do(vec![InputAction::Hold {
                keys: text()?,
                milliseconds,
            }]))
        }
        Name::Wait => Ok(Step::Wait(Duration::from_secs_f64(seconds(WAIT_SECONDS)?))),
    }
}

/// Where an action leaves the mouse.
pub fn leaves_mouse(action: &InputAction) -> Option<(i32, i32)> {
    match action {
        InputAction::Move { x, y } | InputAction::Click { x, y, .. } | InputAction::Scroll { x, y, .. } => {
            Some((*x, *y))
        }
        InputAction::Drag { to: [x, y], .. } => Some((*x, *y)),
        _ => None,
    }
}

pub const DESCRIPTION: &str = "Use the friend's screen, mouse and keyboard, exactly like the computer use tool. Runs the actions in order, stops at the first one that fails, and ends with a fresh screenshot, so plan several at once, such as click, type and press Return. Coordinates are pixels of the latest full screenshot. text holds what to type, the key or combination to press (Return, ctrl+s, alt+Tab, super), or modifier keys to hold during a click or scroll. Use zoom to read small text. The friend sees the mouse move and can take over by touching it.";

pub fn properties() -> Value {
    let point = |what: &str| json!({ "type": "array", "items": { "type": "integer" }, "minItems": 2, "maxItems": 2, "description": what });
    json!({ "actions": { "type": "array", "minItems": 1, "maxItems": MOST, "items": {
        "type": "object",
        "properties": {
            "action": { "type": "string", "enum": NAMES },
            "coordinate": point("[x, y]; a click or scroll without it happens where the mouse is"),
            "start_coordinate": point("[x, y] where a drag begins"),
            "region": { "type": "array", "items": { "type": "integer" }, "minItems": 4, "maxItems": 4, "description": "[x0, y0, x1, y1] for zoom" },
            "text": { "type": "string" },
            "scroll_direction": { "type": "string", "enum": ["up", "down", "left", "right"] },
            "scroll_amount": { "type": "integer", "description": "notches of the wheel" },
            "duration": { "type": "number", "description": "seconds, for hold_key and wait" },
            "repeat": { "type": "integer", "minimum": 1, "maximum": 100, "description": "for key" },
        },
        "required": ["action"],
        "additionalProperties": false,
    } } })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(action: Value) -> Result<Step, String> {
        let action: Action = serde_json::from_value(action).unwrap();
        // The screen is twice as large as the picture.
        plan(&action, &|[x, y]| Ok((x as i32 * 2, y as i32 * 2)), Some((7, 8)))
    }

    #[test]
    fn every_name_is_understood() {
        for name in NAMES {
            let action = json!({ "action": name, "coordinate": [1, 2], "start_coordinate": [3, 4], "region": [0, 0, 9, 9],
                "text": "a", "scroll_direction": "down", "duration": 0.1 });
            assert!(step(action).is_ok(), "{name}");
        }
    }

    #[test]
    fn clicks_land_on_the_screen_and_hold_keys() {
        let click = |x, y, count, modifiers: &[&str]| {
            Step::Do(vec![InputAction::Click {
                x,
                y,
                button: Button::Left,
                count,
                modifiers: modifiers.iter().map(|m| (*m).to_owned()).collect(),
            }])
        };
        assert_eq!(
            step(json!({ "action": "left_click", "coordinate": [10, 20] })),
            Ok(click(20, 40, 1, &[]))
        );
        assert_eq!(
            step(json!({ "action": "double_click", "text": "ctrl+shift" })),
            Ok(click(7, 8, 2, &["ctrl", "shift"])),
            "without a coordinate it happens where the mouse is"
        );
    }

    #[test]
    fn keys_may_follow_each_other() {
        let key = |keys: &str, repeat| InputAction::Key {
            keys: keys.into(),
            repeat,
        };
        assert_eq!(
            step(json!({ "action": "key", "text": "Tab", "repeat": 4 })),
            Ok(Step::Do(vec![key("Tab", 4)]))
        );
        assert_eq!(
            step(json!({ "action": "key", "text": "ctrl+a Delete" })),
            Ok(Step::Do(vec![key("ctrl+a", 1), key("Delete", 1)]))
        );
        assert_eq!(
            step(json!({ "action": "key", "text": " " })),
            Ok(Step::Do(vec![key("space", 1)]))
        );
    }

    #[test]
    fn what_is_missing_is_named() {
        for (action, word) in [
            (json!({ "action": "zoom" }), "region"),
            (json!({ "action": "scroll", "coordinate": [1, 1] }), "scroll_direction"),
            (json!({ "action": "type" }), "text"),
            (json!({ "action": "wait" }), "duration"),
        ] {
            assert!(step(action.clone()).unwrap_err().contains(word), "{action}");
        }
    }
}
