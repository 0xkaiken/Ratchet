//! API execution family (SPEC App. B.2): adapters that talk to model APIs
//! with environment-only credentials (App. B.3).

pub mod openai;

pub use openai::OpenAiCompatible;
