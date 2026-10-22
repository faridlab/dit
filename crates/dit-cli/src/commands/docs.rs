//! `dit docs`: a page from a template, or the generated issue index.

use std::process::ExitCode;

use dit_core::DitError;

use super::{me_for, open};
use crate::cli::Docs;

pub(crate) fn docs(cmd: Docs, explicit: Option<&str>) -> Result<ExitCode, DitError> {
    match cmd {
        Docs::Templates => {
            let dit = open()?;
            for t in dit.doc_templates()? {
                let origin = match (t.built_in, t.overridden) {
                    (true, false) => "",
                    (true, true) => "  (this workspace's version)",
                    (false, _) => "  (this workspace's own)",
                };
                println!("{:<14} {:<20} {}{origin}", t.id, t.folder, t.name);
                println!("{:<14} {:<20} {}", "", "", t.summary);
            }
            Ok(ExitCode::SUCCESS)
        }
        Docs::New { kind, title } => {
            let title = title.join(" ");
            let mut dit = open()?;
            let me = me_for(&dit, explicit);
            let mut tx = dit.transaction(&me)?;
            let path = tx.write_doc_from_template(&kind, &title)?;
            tx.commit(&format!("dit docs new: {path}"))?;
            println!("{path}");
            Ok(ExitCode::SUCCESS)
        }
        Docs::Note {
            title,
            pin,
            body_file,
        } => {
            let body = match &body_file {
                Some(path) => Some(super::read_body_file(path)?),
                None => None,
            };
            let mut dit = open()?;
            let me = me_for(&dit, explicit);
            let mut tx = dit.transaction(&me)?;
            let path = tx.write_note(&title, &pin, body)?;
            tx.commit(&format!("dit docs note: {title}"))?;
            println!("{path}");
            Ok(ExitCode::SUCCESS)
        }
        Docs::Digest {
            source,
            name,
            body_file,
        } => {
            let body = match &body_file {
                Some(path) => Some(super::read_body_file(path)?),
                None => None,
            };
            let mut dit = open()?;
            let me = me_for(&dit, explicit);
            let mut tx = dit.transaction(&me)?;
            let path = tx.write_digest(&source, &name, body)?;
            tx.commit(&format!("dit docs digest: {name}"))?;
            println!("{path}");
            Ok(ExitCode::SUCCESS)
        }
        Docs::Build { index } => {
            if !index {
                eprintln!("dit: nothing to build — pass --index for the issue index README");
                return Ok(ExitCode::from(2));
            }
            let mut dit = open()?;
            if dit.build_docs_index()? {
                println!("wrote the issue index (issues/README.md)");
            } else {
                println!("issue index already current (issues/README.md)");
            }
            Ok(ExitCode::SUCCESS)
        }
    }
}
