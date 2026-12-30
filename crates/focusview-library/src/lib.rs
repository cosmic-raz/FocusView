//! Optional, read-only-media catalog. No GUI, codec, watcher, network or AI dependency.
//! The host must explicitly start a service. Only the private catalog is written.
mod dates;
mod duplicates;
mod enrichment;
mod identities;
mod metadata_replacement;
mod model;
mod places;
mod query;
mod scan;
mod service;
mod store;

pub use dates::{DateSuggestion, UtcDateRange, suggest_dates};
pub use duplicates::{DuplicateOptions, DuplicateSummary};
pub use focusview_metadata::{CaptureDate, PhotoMetadata, State as MetadataState};
pub use metadata_replacement::MetadataReplacement;
pub use model::{Album, Catalog, Entry, Limits, MediaKind, MediaPolicy, PhotoStamp, path_key};
pub use places::PlaceRecord;
pub use query::{MediaFilter, PAGE_SIZE, PlacesView, Query, SortField, View, ViewMode};
pub use service::{Command, Event, Service};
pub use store::Store;

pub type Result<T> = std::result::Result<T, String>;

#[cfg(test)]
mod tests;
