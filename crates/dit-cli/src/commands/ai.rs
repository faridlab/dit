//! `dit ai`: install the agent guide, or print the specification.

use std::process::ExitCode;

use dit_core::DitError;

use super::{ensure_workspace, open};
use crate::cli::AiCmd;

pub(crate) fn ai(cmd: AiCmd) -> Result<ExitCode, DitError> {
    match cmd {
        AiCmd::Spec { topic: None } => {
            let dit = open()?;
            print!("{}", dit.agent_spec());
            Ok(ExitCode::SUCCESS)
        }
        AiCmd::Spec { topic: Some(topic) } => {
            let dit = open()?;
            match dit.agent_topic(&topic) {
                Some(text) => {
                    print!("{text}");
                    Ok(ExitCode::SUCCESS)
                }
                None => Err(DitError::Refuse(format!(
                    "`{topic}` is not a topic — the topics are {}",
                    dit_core::AGENT_TOPICS.join(", ")
                ))),
            }
        }
        AiCmd::Add { tools } => {
            ensure_workspace()?;
            let mut dit = open()?;
            let report = dit.write_agent_docs(&dit_core::AgentDocOptions {
                all: false,
                only: tools,
            })?;
            if report.document_written {
                println!("wrote {}", dit_core::AGENT_DOC_PATH);
            }
            for path in &report.legacy_replaced {
                println!("replaced the old peer-protocol block in {path}");
            }
            if report.changed {
                println!("pointed at it from: {}", report.pointers.join(", "));
            } else {
                println!(
                    "nothing to do — {} already points at the guide",
                    report.pointers.join(", ")
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        AiCmd::Init { all, only } => {
            ensure_workspace()?;
            let mut dit = open()?;
            let report = dit.write_agent_docs(&dit_core::AgentDocOptions { all, only })?;
            if report.document_written {
                println!("wrote {}", dit_core::AGENT_DOC_PATH);
            }
            for path in &report.legacy_replaced {
                println!("replaced the old peer-protocol block in {path}");
            }
            if report.changed {
                println!("pointed at it from: {}", report.pointers.join(", "));
            } else {
                println!("nothing to do — the agent guide is already current");
            }
            Ok(ExitCode::SUCCESS)
        }
    }
}
