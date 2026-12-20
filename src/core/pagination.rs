//! Source-agnostic pagination containers for the multi-source domain model.
//!
//! An offset-based page keeps only what the app uses for paging and display.

use serde::{Deserialize, Serialize};

/// An offset-based page of domain items.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Paged<T> {
  pub items: Vec<T>,
  pub offset: u32,
  pub limit: u32,
  pub total: u32,
  pub next: Option<String>,
  pub previous: Option<String>,
}

impl<T> Default for Paged<T> {
  fn default() -> Self {
    Paged {
      items: Vec::new(),
      offset: 0,
      limit: 0,
      total: 0,
      next: None,
      previous: None,
    }
  }
}
