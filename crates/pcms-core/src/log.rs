//! The event log as a file: one JSON event per line, append-only.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::Path;

use crate::Event;

/// Reads every event. Blank lines are skipped; a malformed line is an error
/// that names its line number.
pub fn read(path: &Path) -> io::Result<Vec<Event>> {
    let text = fs::read_to_string(path)?;
    let mut events = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let event = serde_json::from_str(line).map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{}:{}: invalid event: {error}", path.display(), index + 1),
            )
        })?;
        events.push(event);
    }
    Ok(events)
}

/// Appends one event, creating the file if needed.
pub fn append(path: &Path, event: &Event) -> io::Result<()> {
    let mut line = serde_json::to_string(event).map_err(io::Error::other)?;
    line.push('\n');
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    // One write call, so concurrent appenders cannot interleave within a line.
    file.write_all(line.as_bytes())?;
    file.sync_data()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EventKind, Stage, Verdict};

    #[test]
    fn appended_events_read_back_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("events.jsonl");
        let events = [
            Event {
                at_ms: 1,
                kind: EventKind::Submitted {
                    run: 1,
                    party: "alice".into(),
                    problem: "A".into(),
                },
            },
            Event {
                at_ms: 2,
                kind: EventKind::Judged {
                    run: 1,
                    stage: Stage::Pretests,
                    verdict: Verdict::Accepted,
                    failed_test: None,
                },
            },
        ];
        for event in &events {
            append(&path, event).unwrap();
        }
        assert_eq!(read(&path).unwrap(), events);
    }

    #[test]
    fn malformed_line_names_its_number() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("events.jsonl");
        fs::write(&path, "\n{\"at_ms\":1,\"type\":\"nonsense\"}\n").unwrap();
        let error = read(&path).unwrap_err();
        assert!(error.to_string().contains(":2: invalid event"), "{error}");
    }
}
