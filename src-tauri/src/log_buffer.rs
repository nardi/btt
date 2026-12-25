//! Keeps the most recent log lines in memory, so a problem report can include them.

use std::collections::VecDeque;
use std::io;
use std::sync::{Arc, Mutex, PoisonError};

use tracing_subscriber::fmt::MakeWriter;

/// Number of log lines a report includes at most.
const KEPT_LOG_LINES: usize = 500;

/// The most recent log lines, shared between the logger and the report command.
#[derive(Clone, Default)]
pub struct RecentLogLines(Arc<Mutex<VecDeque<String>>>);

impl RecentLogLines {
    /// Returns the kept lines, oldest first, as one text.
    pub fn text(&self) -> String {
        let lines = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let mut text = String::new();
        for line in lines.iter() {
            text.push_str(line);
            text.push('\n');
        }
        text
    }

    /// Adds formatted log output, which can hold several lines, and drops the oldest lines
    /// beyond the limit.
    fn push(&self, output: &[u8]) {
        let mut lines = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        for line in String::from_utf8_lossy(output).lines() {
            if lines.len() == KEPT_LOG_LINES {
                lines.pop_front();
            }
            lines.push_back(line.to_owned());
        }
    }
}

/// Receives the output of one log event for `RecentLogLines`.
pub struct RecentLogLinesWriter(RecentLogLines);

impl io::Write for RecentLogLinesWriter {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.0.push(buffer);
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for RecentLogLines {
    type Writer = RecentLogLinesWriter;

    fn make_writer(&'a self) -> Self::Writer {
        RecentLogLinesWriter(self.clone())
    }
}

#[cfg(test)]
mod tests {
    //! Demonstrations of the log lines that a problem report includes.

    use std::io::Write as _;

    use tracing_subscriber::fmt::MakeWriter as _;

    use crate::log_buffer::{RecentLogLines, RecentLogLinesWriter};

    /// A tracing subscriber that writes into the lines keeps the message of each event.
    #[test]
    fn a_subscriber_keeps_the_logged_messages() {
        let lines = RecentLogLines::default();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(lines.clone())
            .finish();

        tracing::subscriber::with_default(subscriber, || tracing::info!("opened a trip"));

        assert!(lines.text().contains("opened a trip"));
    }

    /// Only the newest lines are kept, so a long run does not fill the memory.
    #[test]
    fn the_oldest_lines_are_dropped_beyond_the_limit() {
        let lines = RecentLogLines::default();
        let mut writer: RecentLogLinesWriter = lines.make_writer();

        for number in 0..=super::KEPT_LOG_LINES {
            // The writer takes each call as whole lines, as it gets one call for each log event.
            writer
                .write_all(format!("line {number}\n").as_bytes())
                .unwrap();
        }
        writer.flush().unwrap();

        let text = lines.text();
        assert_eq!(text.lines().count(), super::KEPT_LOG_LINES);
        assert_eq!(text.lines().next(), Some("line 1"));
    }
}
