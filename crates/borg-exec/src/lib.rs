//! Info: (20261219 - Luphia) 執行世界：唯一的行動管線、shell 解析、防禦規則與沙箱（PLAN §3.2、§9.2、§10.6）。

pub mod pipeline;
pub mod shell;

pub use pipeline::{
    ExecError, ExecResult, Judge, JudgeUnavailable, Opinion, Pipeline, Provider, Situation,
};
pub mod classify;
pub use classify::{plan_run, read_only, RunPlan};
pub mod runner;
pub use runner::{run, CancelToken, Dispatcher, ExecReport, RunSpec};
pub mod proxy;
pub mod sandbox;
pub mod tls;
