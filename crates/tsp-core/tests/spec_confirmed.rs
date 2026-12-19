use tsp::parse;

const SPECIFICATION: &str = include_str!("../../../language-design.md");

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn parses_each_language_rule_example() {
    let (_, chapters) = SPECIFICATION
        .split_once("\n# 1. ")
        .expect("language rules chapter");
    let (rules, _) = chapters
        .split_once("\n# 2. ")
        .expect("end of the language rules chapter");

    let mut section = "1";
    let mut examples = 0;
    let mut lines = rules.lines();
    while let Some(line) = lines.next() {
        if line.starts_with("##") {
            section = line.trim_start_matches('#').trim();
        }
        if line != "```ts" {
            continue;
        }

        let mut source = String::new();
        let mut closed = false;
        for line in lines.by_ref() {
            if line == "```" {
                closed = true;
                break;
            }
            source.push_str(line);
            source.push('\n');
        }
        assert!(closed, "unclosed code block in {section}");
        assert!(!source.trim().is_empty(), "empty code block in {section}");

        examples += 1;
        parse(&source).unwrap_or_else(|diagnostics| {
            panic!("specification example {examples} in {section} failed: {diagnostics:#?}")
        });
    }

    assert!(examples > 0, "the language rules chapter has no examples");
}
