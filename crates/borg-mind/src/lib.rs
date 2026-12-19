//! Info: (20261219 - Luphia)
//! 認知循環的 Kernel 端：模型的行動格式與任務自檢。
//!
//! 完整的 8 階段認知循環、playbook 比對與 delegate 在 M4（`docs/design/PLAN.md` §6）；
//! 這裡先實作可以獨立測試、而且 M1 就需要的部分。

pub mod acceptance;
pub mod action;
pub mod claims;
pub mod commission;
pub mod context;
pub mod delegate;
pub mod experience;
pub mod finance;
pub mod foresight;
pub mod hire;
pub mod jury;
pub mod ladder;
pub mod learning;
pub mod lessons;
pub mod peers;
pub mod playbook;
pub mod privacy;
pub mod selfcheck;
pub mod stages;
pub mod starter;
pub mod survival;
pub mod unit;

pub use action::{action_schema, attached_subgoal, ActionError, ModelAction, SubgoalStatus};
pub use playbook::{Playbook, PlaybookStep};
pub use selfcheck::{
    decide, Calibration, Choice, Decision, DecisionInput, Handoff, Monitor, MonitorConfig, Signal,
    StepObservation,
};
