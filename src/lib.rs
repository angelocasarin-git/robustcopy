pub mod classify;
pub mod cli;
pub mod config;
pub mod engine;
pub mod filter;
pub mod fs_ops;
pub mod output;
pub mod stats;

use cli::{ParseOutcome, help_text, parse_args};
use output::{Logger, print_header};
use std::sync::atomic::AtomicBool;
use std::time::SystemTime;

pub fn run(args: &[String], interrupted: &AtomicBool) -> u8 {
    match parse_args(args) {
        Ok(ParseOutcome::Help) => {
            print!("{}", help_text());
            0
        }
        Ok(ParseOutcome::Version) => {
            println!("roborustcopy {}", env!("CARGO_PKG_VERSION"));
            0
        }
        Ok(ParseOutcome::Quit(cfg)) => {
            if let Ok(logger) = Logger::new(&cfg) {
                print_header(&logger, &cfg, SystemTime::now());
                logger.flush();
            }
            0
        }
        Ok(ParseOutcome::Run(cfg)) => engine::execute(&cfg, interrupted),
        Err(msg) => {
            eprintln!("ERROR : {msg}");
            eprintln!("       Simple Usage :: roborustcopy source destination /MIR");
            eprintln!("       For more help :: roborustcopy /?");
            16
        }
    }
}
