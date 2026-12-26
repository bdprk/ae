//! Cooperative task turns for the MIR host adapter.

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::ThreadId;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Turn {
    Wait,
    Run,
    Yielded,
    Done,
}

pub struct TaskNode {
    state: Mutex<Turn>,
    cv: Condvar,
}

impl TaskNode {
    pub(crate) fn new() -> Self {
        Self {
            state: Mutex::new(Turn::Wait),
            cv: Condvar::new(),
        }
    }

    pub(crate) fn set(&self, turn: Turn) {
        *self.state.lock().unwrap_or_else(|e| e.into_inner()) = turn;
        self.cv.notify_all();
    }

    pub(crate) fn wait_until(&self, want: &[Turn]) -> Turn {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        while !want.contains(&*state) {
            state = self.cv.wait(state).unwrap_or_else(|e| e.into_inner());
        }
        *state
    }
}

pub(crate) struct TaskTable {
    pub current: HashMap<ThreadId, Arc<TaskNode>>,
}

impl TaskTable {
    pub(crate) fn new() -> Self {
        Self {
            current: HashMap::new(),
        }
    }
}
