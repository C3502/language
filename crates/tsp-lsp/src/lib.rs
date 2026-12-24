pub mod analysis;
pub mod auto_import;
pub mod i18n;
pub mod protocol;
pub mod server;
pub mod stdlib_files;
pub mod text;

pub use i18n::Locale;
pub use server::{run_stdio, Server};

use std::collections::HashSet;
use std::path::Path;
use tsp::project::{build_module_graph_with_target, ProjectSource};
use tsp::CompilationTarget;

/// Reading a static dependency can reveal a computed import on the next graph pass.
pub fn load_project_dependencies<E>(
    sources: &mut Vec<ProjectSource>,
    target: CompilationTarget,
    mut read_source: impl FnMut(&Path) -> Result<Option<String>, E>,
) -> Result<(), E> {
    let mut visited: HashSet<_> = sources.iter().map(|source| source.path.clone()).collect();
    loop {
        let graph = build_module_graph_with_target(sources, target);
        let previous_len = sources.len();
        for path in graph.dependency_candidates() {
            if visited.insert(path.clone()) {
                if let Some(text) = read_source(&path)? {
                    sources.push(ProjectSource::new(path, text));
                }
            }
        }
        if sources.len() == previous_len {
            return Ok(());
        }
    }
}
