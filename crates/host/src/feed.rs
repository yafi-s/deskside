//! The live list of what Claude does, shown in the friend's window.

use std::collections::VecDeque;

use deskside_core::clean;
use deskside_core::protocol::{Request, limits};

use crate::risk;

const KEEP: usize = 2_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Working,
    /// Waiting for the friend's answer.
    Waiting,
    Done,
    Declined,
    Stopped,
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Look,
    Screen,
    File,
    Command,
    Download,
    Open,
    Hand,
    Message,
    Undo,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub id: u64,
    pub time: chrono::DateTime<chrono::Local>,
    pub icon: Icon,
    pub title: String,
    pub detail: Option<String>,
    pub status: Status,
    /// Identical looks in a row are shown once with a count.
    pub count: u32,
}

#[derive(Default)]
pub struct Feed {
    entries: VecDeque<Entry>,
    next: u64,
    dropped: usize,
}

impl Feed {
    pub fn start(&mut self, request: &Request) -> u64 {
        let icon = icon(request);
        let title = match request {
            Request::Tell { message } => clean::truncate(&clean::text(message), limits::MESSAGE),
            _ => clean::line(&risk::describe(request), 300),
        };
        let detail = match request {
            Request::RunCommand { command, .. } => Some(clean::reveal(command)),
            _ => None,
        };
        if let Some(last) = self.entries.back_mut() {
            let repeat = matches!(icon, Icon::Look | Icon::Screen | Icon::Hand)
                && last.title == title
                && last.status == Status::Done;
            if repeat {
                last.count += 1;
                last.status = Status::Working;
                return last.id;
            }
        }
        self.next += 1;
        self.entries.push_back(Entry {
            id: self.next,
            time: chrono::Local::now(),
            icon,
            title,
            detail,
            status: Status::Working,
            count: 1,
        });
        if self.entries.len() > KEEP {
            // Forget looks and messages first, then things that did not
            // happen. A flood of harmless entries cannot push out an action.
            let minor = |e: &Entry| matches!(e.icon, Icon::Look | Icon::Screen | Icon::Message);
            let nothing = |e: &Entry| matches!(e.status, Status::Declined | Status::Failed(_));
            let find = |test: &dyn Fn(&Entry) -> bool| self.entries.iter().position(test);
            let at = find(&minor).or_else(|| find(&nothing)).unwrap_or(0);
            self.entries.remove(at);
            self.dropped += 1;
        }
        self.next
    }

    pub fn update(&mut self, id: u64, status: Status) {
        if let Some(entry) = self.entries.iter_mut().rev().find(|e| e.id == id) {
            entry.status = status;
        }
    }

    /// How many entries no longer fit in the list. The log file has them.
    pub fn dropped(&self) -> usize {
        self.dropped
    }

    /// An entry as one line for the log file.
    pub fn log_line(&self, id: u64) -> Option<String> {
        let entry = self.entries.iter().rev().find(|e| e.id == id)?;
        let detail = entry
            .detail
            .as_deref()
            .map(|d| format!("  |  {}", d.replace('\n', " / ")))
            .unwrap_or_default();
        let time = entry.time.format("%Y-%m-%d %H:%M:%S");
        Some(format!(
            "{time}  {:?}  {}{detail}\n",
            entry.status,
            clean::line(&entry.title, 600)
        ))
    }

    pub fn entries(&self) -> Vec<Entry> {
        self.entries.iter().cloned().collect()
    }
}

fn icon(request: &Request) -> Icon {
    match request {
        Request::Screenshot { .. } | Request::ListWindows | Request::UiTree { .. } => Icon::Screen,
        Request::WriteFile { .. }
        | Request::EditFile { .. }
        | Request::MakeDir { .. }
        | Request::Move { .. }
        | Request::Copy { .. }
        | Request::Delete { .. }
        // Not a mere look: a copy leaves this PC.
        | Request::FetchFile { .. } => Icon::File,
        Request::RunCommand { .. } | Request::StopJob { .. } => Icon::Command,
        Request::Download { .. } => Icon::Download,
        Request::Open { .. } => Icon::Open,
        Request::Input { .. } | Request::UiAct { .. } | Request::FocusWindow { .. } => Icon::Hand,
        Request::Tell { .. } | Request::Ask { .. } => Icon::Message,
        Request::Undo { .. } => Icon::Undo,
        _ => Icon::Look,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flood_of_messages_cannot_push_out_an_action() {
        let mut feed = Feed::default();
        feed.start(&Request::Delete {
            path: "important".into(),
        });
        for n in 0..KEEP + 50 {
            feed.start(&Request::Tell { message: n.to_string() });
        }
        let entries = feed.entries();
        assert_eq!(entries.len(), KEEP);
        assert_eq!(entries[0].title, "Delete important");
    }

    #[test]
    fn repeated_looks_collapse_but_commands_do_not() {
        let mut feed = Feed::default();
        for _ in 0..3 {
            let id = feed.start(&Request::ListWindows);
            feed.update(id, Status::Done);
        }
        let run = Request::RunCommand {
            command: "x".into(),
            cwd: None,
            timeout_secs: None,
            background: false,
            admin: false,
            why: None,
        };
        for _ in 0..2 {
            let id = feed.start(&run);
            feed.update(id, Status::Done);
        }
        let entries = feed.entries();
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].count, 3);
    }
}
