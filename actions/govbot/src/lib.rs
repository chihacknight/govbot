//! A type-safe, functional reactive library for processing pipeline log files.
//!
//! This library provides a reactive stream-based API for discovering, filtering,
//! sorting, and processing JSON log files from pipeline repositories.

pub mod checkout;
pub mod city_check;
pub mod config;
pub mod contribute;
pub mod contribute_daemon;
pub mod contribute_service;
pub mod embeddings;
pub mod error;
pub mod filter;
pub mod git;
pub mod index;
pub mod issues;
pub mod issues_tune;
pub mod layout;
pub mod locale_generated;
pub mod locate;
pub mod logs_jsonl;
pub mod pipeline;
pub mod processor;
pub mod publish;
pub mod query;
pub mod reps;
pub mod roster;
pub mod rss;
pub mod selectors;
pub mod signing;
pub mod self_update;
pub mod update_check;
pub mod summarize;
pub mod summary;
pub mod tagcache;
pub mod types;
pub mod ward;
pub mod wizard;

pub use config::{Config, ConfigBuilder, JoinOption, SortOrder};
pub use embeddings::{
    hash_text, BillTagResult, ScoreBreakdown, TagDefinition, TagFile, TagFileMetadata, TagMatcher,
};
pub use error::{Error, Result};
pub use filter::{FilterAlias, FilterManager, FilterResult, LogFilter};
pub use locale::WorkingLocale;
pub use locale_generated as locale;
pub use processor::PipelineProcessor;
pub use query::{QueryKind, QueryRequest, QueryResponse};
pub use types::{LogContent, LogEntry, Metadata, VoteEventResult};

/// Re-export commonly used types for convenience
pub mod prelude {
    pub use crate::config::{Config, ConfigBuilder, JoinOption, SortOrder};
    pub use crate::error::{Error, Result};
    pub use crate::locale::WorkingLocale;
    pub use crate::processor::PipelineProcessor;
    pub use crate::types::{LogContent, LogEntry, Metadata, VoteEventResult};
    pub use futures::StreamExt;
}
