use super::*;
use tsp_pkg::{canonicalize_path, directory_of, normalize_path};

fn build_graph(entry: &str, files: &[(&str, &str)]) -> ModuleGraph {
    let mut fs = MemoryFs::new();
    for (path, source) in files {
        fs.add(*path, *source);
    }
    ModuleGraph::build(entry, &fs)
}

fn assert_no_diagnostics(graph: &ModuleGraph) {
    assert!(
        graph.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        graph
            .diagnostics
            .iter()
            .map(|diagnostic| diagnostic.message.as_str())
            .collect::<Vec<_>>()
    );
}

fn module_paths(graph: &ModuleGraph) -> Vec<String> {
    let mut paths: Vec<String> = graph
        .iter()
        .filter(|module| !module.is_stdlib)
        .map(|module| module.path.clone())
        .collect();
    paths.sort();
    paths
}

#[test]
fn directory_and_normalization_cover_unix_and_windows_roots() {
    assert_eq!(directory_of("/a/b/main.tsp"), "/a/b");
    assert_eq!(directory_of("/main.tsp"), "/");
    assert_eq!(directory_of("main.tsp"), "");
    assert_eq!(directory_of("dir/main.tsp"), "dir");
    assert_eq!(directory_of("dir\\main.tsp"), "dir");
    assert_eq!(directory_of("C:/Users/foo/main.tsp"), "C:/Users/foo");
    assert_eq!(directory_of("C:\\Users\\foo\\main.tsp"), "C:/Users/foo");
    assert_eq!(directory_of("C:\\main.tsp"), "C:/");
    assert_eq!(directory_of("C:relative\\main.tsp"), "C:relative");
    assert_eq!(
        directory_of("\\\\server\\share\\dir\\main.tsp"),
        "//server/share/dir"
    );
    assert_eq!(directory_of("//server/share/main.tsp"), "//server/share/");

    assert_eq!(normalize_path("/a/b", "../c"), "/a/c");
    assert_eq!(normalize_path("/", "../c"), "/c");
    assert_eq!(normalize_path("", "./c"), "c");
    assert_eq!(normalize_path("dir", "../c"), "c");
    assert_eq!(normalize_path("C:/Users/foo", "../bar"), "C:/Users/bar");
    assert_eq!(normalize_path("C:/", "../bar"), "C:/bar");
    assert_eq!(normalize_path("C:", "../bar"), "C:../bar");
    assert_eq!(
        normalize_path("//server/share/proj", "../bar"),
        "//server/share/bar"
    );
    assert_eq!(
        normalize_path("//server/share", "../../../bar"),
        "//server/share/bar"
    );
    assert_eq!(
        normalize_path("C:\\Users\\foo", ".\\bar\\..\\baz"),
        "C:/Users/foo/baz"
    );
    assert_eq!(
        canonicalize_path("C:\\Users\\foo\\..\\bar\\.\\main.tsp"),
        "C:/Users/bar/main.tsp"
    );
    assert_eq!(
        canonicalize_path("\\\\server\\share\\proj\\main.tsp"),
        "//server/share/proj/main.tsp"
    );
}

#[test]
fn memory_fs_matches_forward_and_backslash_paths() {
    let fs = MemoryFs::new().with("C:\\dir\\main.tsp", "source");
    assert_eq!(fs.read_module("C:/dir/main.tsp").as_deref(), Some("source"));
    assert_eq!(
        fs.read_module("C:\\dir\\main.tsp").as_deref(),
        Some("source")
    );

    let fs = MemoryFs::new().with("C:/dir/main.tsp", "source");
    assert_eq!(
        fs.read_module("C:\\dir\\main.tsp").as_deref(),
        Some("source")
    );
    assert_eq!(fs.read_module("C:/dir/main.tsp").as_deref(), Some("source"));
}

#[test]
fn escaped_relative_specifier_resolves_after_decoding() {
    let graph = build_graph(
        "/entry.tsp",
        &[
            (
                "/entry.tsp",
                r#"import { value } from "./dir/\u0061";
export const result: Int = value;
"#,
            ),
            ("/dir/a.tsp", "export const value: Int = 1;\n"),
        ],
    );
    assert_no_diagnostics(&graph);
    let dependency = graph
        .resolve_specifier(graph.entry, r#""./dir/\u0061""#)
        .expect("escaped module specifier resolves");
    assert_eq!(graph.module(dependency).path, "/dir/a.tsp");
    assert_eq!(graph.dependencies(graph.entry), &[dependency]);
}

#[test]
fn windows_drive_paths_resolve_relative_parent_and_cyclic_imports() {
    let entry = r"C:\Users\RUNNER~1\AppData\Local\Temp\proj\main.tsp";
    let graph = build_graph(
        entry,
        &[
            (
                r"C:\Users\RUNNER~1\AppData\Local\Temp\proj\main.tsp",
                r#"import { doubleValue } from "./math_utils";
import { nested } from "./nested/a";
import { sibling } from "../sibling";

export let value: Int = doubleValue(1) + nested + sibling;
"#,
            ),
            (
                r"C:\Users\RUNNER~1\AppData\Local\Temp\proj\math_utils.tsp",
                r#"import { value } from "./main";

export function doubleValue(v: Int): Int { return v * 2 + value; }
"#,
            ),
            (
                r"C:\Users\RUNNER~1\AppData\Local\Temp\proj\nested\a.tsp",
                "export let nested: Int = 1;\n",
            ),
            (
                r"C:\Users\RUNNER~1\AppData\Local\Temp\sibling.tsp",
                "export let sibling: Int = 1;\n",
            ),
        ],
    );
    assert_no_diagnostics(&graph);
    assert_eq!(
        module_paths(&graph),
        vec![
            "C:/Users/RUNNER~1/AppData/Local/Temp/proj/main.tsp",
            "C:/Users/RUNNER~1/AppData/Local/Temp/proj/math_utils.tsp",
            "C:/Users/RUNNER~1/AppData/Local/Temp/proj/nested/a.tsp",
            "C:/Users/RUNNER~1/AppData/Local/Temp/sibling.tsp",
        ]
    );

    let main_id = graph.entry;
    let entry_module = graph
        .module_by_path(entry)
        .expect("entry is found by its Windows path");
    assert_eq!(entry_module.id, main_id);
    assert_eq!(
        entry_module.path,
        "C:/Users/RUNNER~1/AppData/Local/Temp/proj/main.tsp"
    );
    assert!(graph
        .module_by_path("C:/Users/RUNNER~1/AppData/Local/Temp/proj/main.tsp")
        .is_some());

    let math_id = graph
        .resolve_specifier(main_id, "./math_utils")
        .expect("math_utils resolves");
    assert_eq!(
        graph.module(math_id).path,
        "C:/Users/RUNNER~1/AppData/Local/Temp/proj/math_utils.tsp"
    );
    assert_eq!(
        graph.resolve_specifier(main_id, ".\\math_utils"),
        Some(math_id)
    );
    assert_eq!(
        graph
            .module(graph.resolve_specifier(main_id, "./nested/a").unwrap())
            .path,
        "C:/Users/RUNNER~1/AppData/Local/Temp/proj/nested/a.tsp"
    );
    assert_eq!(
        graph
            .module(graph.resolve_specifier(main_id, "../sibling").unwrap())
            .path,
        "C:/Users/RUNNER~1/AppData/Local/Temp/sibling.tsp"
    );
    // The cyclic back-import deduplicates to the entry module.
    assert_eq!(graph.resolve_specifier(math_id, "./main"), Some(main_id));
}

#[test]
fn windows_drive_root_imports_preserve_drive_root() {
    let entry = r"C:\main.tsp";
    let graph = build_graph(
        entry,
        &[
            (
                entry,
                r#"import { dep } from "./dep";
import { rootParent } from "../dep";

export let value: Int = dep + rootParent;
"#,
            ),
            (
                r"C:\dep.tsp",
                "export let dep: Int = 1;\nexport let rootParent: Int = 2;\n",
            ),
        ],
    );
    assert_no_diagnostics(&graph);
    assert_eq!(module_paths(&graph), vec!["C:/dep.tsp", "C:/main.tsp"]);

    let main_id = graph.entry;
    let dep_id = graph
        .resolve_specifier(main_id, "./dep")
        .expect("`./dep` resolves from drive root");
    assert_eq!(graph.module(dep_id).path, "C:/dep.tsp");
    assert_eq!(
        graph.resolve_specifier(main_id, "../dep"),
        Some(dep_id),
        "`..` must not pop the drive root"
    );
    assert_eq!(
        graph.module_by_path("C:\\main.tsp").map(|m| m.id),
        Some(main_id)
    );
}

#[test]
fn windows_drive_relative_paths_keep_drive_prefix() {
    let entry = r"C:relative\main.tsp";
    let graph = build_graph(
        entry,
        &[
            (entry, "import { dep } from \"./dep\";\n"),
            (r"C:relative\dep.tsp", "export let dep: Int = 1;\n"),
        ],
    );
    assert_no_diagnostics(&graph);
    assert_eq!(
        module_paths(&graph),
        vec!["C:relative/dep.tsp", "C:relative/main.tsp"]
    );
    assert_eq!(
        graph.module_by_path(r"C:relative\main.tsp").map(|m| m.id),
        Some(graph.entry)
    );
}

#[test]
fn windows_unc_paths_preserve_server_and_share() {
    let entry = r"\\server\share\proj\main.tsp";
    let graph = build_graph(
        entry,
        &[
            (
                entry,
                r#"import { local } from "./dep";
import { parent } from "../dep";

export let value: Int = local + parent;
"#,
            ),
            (
                r"\\server\share\proj\dep.tsp",
                "export let local: Int = 1;\n",
            ),
            (r"\\server\share\dep.tsp", "export let parent: Int = 2;\n"),
        ],
    );
    assert_no_diagnostics(&graph);
    assert_eq!(
        module_paths(&graph),
        vec![
            "//server/share/dep.tsp",
            "//server/share/proj/dep.tsp",
            "//server/share/proj/main.tsp",
        ]
    );

    let main_id = graph.entry;
    assert_eq!(
        graph
            .module_by_path("//server/share/proj/main.tsp")
            .map(|m| m.id),
        Some(main_id)
    );
    assert_eq!(
        graph
            .module(graph.resolve_specifier(main_id, "./dep").unwrap())
            .path,
        "//server/share/proj/dep.tsp"
    );
    assert_eq!(
        graph
            .module(graph.resolve_specifier(main_id, "../dep").unwrap())
            .path,
        "//server/share/dep.tsp"
    );
}

#[test]
fn unix_absolute_and_relative_paths_still_resolve() {
    let absolute = build_graph(
        "/virtual/project/main.tsp",
        &[
            (
                "/virtual/project/main.tsp",
                r#"import { dep } from "./dep";
import { parent } from "../dep";

export let value: Int = dep + parent;
"#,
            ),
            ("/virtual/project/dep.tsp", "export let dep: Int = 1;\n"),
            ("/virtual/dep.tsp", "export let parent: Int = 2;\n"),
        ],
    );
    assert_no_diagnostics(&absolute);
    assert_eq!(
        module_paths(&absolute),
        vec![
            "/virtual/dep.tsp",
            "/virtual/project/dep.tsp",
            "/virtual/project/main.tsp",
        ]
    );
    let main_id = absolute.entry;
    assert_eq!(
        absolute
            .module(absolute.resolve_specifier(main_id, "./dep").unwrap())
            .path,
        "/virtual/project/dep.tsp"
    );
    assert_eq!(
        absolute
            .module(absolute.resolve_specifier(main_id, "../dep").unwrap())
            .path,
        "/virtual/dep.tsp"
    );

    let root = build_graph(
        "/main.tsp",
        &[
            ("/main.tsp", "import { dep } from \"../dep\";\n"),
            ("/dep.tsp", "export let dep: Int = 1;\n"),
        ],
    );
    assert_no_diagnostics(&root);
    assert_eq!(module_paths(&root), vec!["/dep.tsp", "/main.tsp"]);
    assert_eq!(
        root.resolve_specifier(root.entry, "../dep"),
        root.module_by_path("/dep.tsp").map(|m| m.id)
    );

    let relative = build_graph(
        "dir/main.tsp",
        &[
            (
                "dir/main.tsp",
                r#"import { dep } from "./dep";
import { sibling } from "../sibling";

export let value: Int = dep + sibling;
"#,
            ),
            ("dir/dep.tsp", "export let dep: Int = 1;\n"),
            ("sibling.tsp", "export let sibling: Int = 2;\n"),
        ],
    );
    assert_no_diagnostics(&relative);
    assert_eq!(
        module_paths(&relative),
        vec!["dir/dep.tsp", "dir/main.tsp", "sibling.tsp"]
    );
    let main_id = relative.entry;
    assert_eq!(
        relative
            .module(relative.resolve_specifier(main_id, "./dep").unwrap())
            .path,
        "dir/dep.tsp"
    );
    assert_eq!(
        relative
            .module(relative.resolve_specifier(main_id, "../sibling").unwrap())
            .path,
        "sibling.tsp"
    );
}
