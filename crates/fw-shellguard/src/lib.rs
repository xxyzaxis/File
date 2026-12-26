#![deny(clippy::unwrap_used)]
#![cfg_attr(test, allow(clippy::unwrap_used))]

pub mod beside;
pub mod cli;
pub mod dryrun;
pub mod fakes;
pub mod json;
pub mod machine;
pub mod messages;
pub mod paths;
pub mod runner;
pub mod statefile;
pub mod sys;
pub mod tbctl;
pub mod tbfakes;
pub mod tbmodel;
pub mod tbwork;
pub mod win;
pub mod winro;

#[cfg(test)]
mod machine_tests;
#[cfg(test)]
mod runner_tests;
#[cfg(test)]
mod tbbeside_tests;
#[cfg(test)]
mod tbctl_tests;
#[cfg(test)]
mod tbedge_tests;
