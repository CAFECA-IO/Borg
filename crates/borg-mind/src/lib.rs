//! 認知循環的 Kernel 端：模型的行動格式與任務自檢。
//!
//! 完整的 8 階段認知循環、playbook 比對與 delegate 在 M4（`docs/design/PLAN.md` §6）；
//! 這裡先實作可以獨立測試、而且 M1 就需要的部分。

pub mod action;
pub mod selfcheck;

pub use action::{action_schema, ActionError, ModelAction};
pub use selfcheck::{
    decide, Calibration, Choice, Decision, DecisionInput, Handoff, Monitor, MonitorConfig, Signal,
    StepObservation,
};
