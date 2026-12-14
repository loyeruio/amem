pub mod distiller;
pub(crate) mod editor;
pub(crate) mod history;
pub mod parser;
mod versioning;
pub mod watcher;

pub(crate) fn topic_citations(line: &str) -> impl Iterator<Item = &str> {
    distiller::wiki_citations(line)
}
