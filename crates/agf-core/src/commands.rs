//! Local command observations. A receipt or late lookup cannot undo a terminal result.
use anyhow::{Result, ensure};
use std::collections::VecDeque;

#[derive(Clone, Debug)]
pub struct CommandState {
    pub id: String,
    pub status: String,
    pub message: String,
}
impl CommandState {
    pub fn terminal(&self) -> bool {
        matches!(self.status.as_str(), "succeeded" | "rejected" | "failed")
    }
}
#[derive(Clone, Debug, Default)]
pub struct CommandLedger {
    entries: VecDeque<CommandState>,
}
impl CommandLedger {
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &CommandState> {
        self.entries.iter()
    }
    pub fn reserve(&mut self, id: &str, limit: usize) -> Result<()> {
        ensure!(
            !self.entries.iter().any(|c| c.id == id),
            "command ID already registered"
        );
        ensure!(
            self.iter().filter(|c| !c.terminal()).count() < limit.min(32),
            "待确认的命令已满"
        );
        if self.entries.len() >= 64
            && let Some(i) = self.entries.iter().position(CommandState::terminal)
        {
            self.entries.remove(i);
        }
        self.entries.push_back(CommandState {
            id: id.into(),
            status: "pending".into(),
            message: "正在提交".into(),
        });
        Ok(())
    }
    pub fn observe(&mut self, id: &str, status: &str, message: &str) {
        if let Some(c) = self.entries.iter_mut().find(|c| c.id == id)
            && !c.terminal()
        {
            c.status = status.into();
            c.message = message.into();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn terminal_is_monotonic_and_unknown_keeps_its_slot() {
        let mut ledger = CommandLedger::default();
        ledger.reserve("one", 1).unwrap();
        ledger.observe("one", "unknown", "查无结果");
        assert!(ledger.reserve("two", 1).is_err());
        ledger.observe("one", "succeeded", "已完成");
        ledger.observe("one", "pending", "迟到的回执");
        ledger.observe("one", "unknown", "迟到的查询");
        assert_eq!(ledger.iter().next().unwrap().status, "succeeded");
        ledger.reserve("two", 1).unwrap();
    }
}
