use tsp::parse;

const CONFIRMED_SPEC_EXAMPLES: &str = include_str!("fixtures/spec_confirmed.tsp");

struct ExampleBlock<'a> {
    label: &'a str,
    source: &'a str,
}

fn example_blocks(source: &str) -> Vec<ExampleBlock<'_>> {
    let mut blocks = Vec::new();
    let mut current = None;
    let mut offset = 0;

    for line in source.split_inclusive('\n') {
        let marker = line.trim();
        if marker.starts_with("// spec-block:") || marker.starts_with("// spec-inline:") {
            if let Some((label, start)) = current.take() {
                blocks.push(ExampleBlock {
                    label,
                    source: &source[start..offset],
                });
            }
            current = Some((marker, offset + line.len()));
        }
        offset += line.len();
    }

    if let Some((label, start)) = current {
        blocks.push(ExampleBlock {
            label,
            source: &source[start..],
        });
    }

    blocks
}

#[test]
fn parses_every_confirmed_specification_example() {
    let source_file = parse(CONFIRMED_SPEC_EXAMPLES).unwrap_or_else(|diagnostics| {
        panic!(
            "the confirmed specification examples must parse, diagnostics: {}",
            diagnostics
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        )
    });

    assert!(!source_file.statements.is_empty());
    assert_eq!(source_file.span.end, CONFIRMED_SPEC_EXAMPLES.len());
}

#[test]
fn parses_each_confirmed_example_block_independently() {
    let blocks = example_blocks(CONFIRMED_SPEC_EXAMPLES);
    let confirmed = blocks
        .iter()
        .filter(|block| block.label.starts_with("// spec-block:"))
        .collect::<Vec<_>>();

    assert_eq!(confirmed.len(), 25);
    for (index, block) in confirmed.iter().enumerate() {
        let expected_prefix = format!("// spec-block: {:03}", index + 1);
        assert!(
            block.label.starts_with(&expected_prefix),
            "expected confirmed block {}, found {}",
            expected_prefix,
            block.label
        );
        assert!(
            !block.source.trim().is_empty(),
            "confirmed block {} is empty",
            block.label
        );
        parse(block.source).unwrap_or_else(|diagnostics| {
            panic!(
                "confirmed block {} must parse independently, diagnostics: {}",
                block.label,
                diagnostics
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("; ")
            )
        });
    }

    let inline = blocks
        .iter()
        .find(|block| block.label.starts_with("// spec-inline:"))
        .expect("the confirmed 1.12.5 inline example must be represented");
    parse(inline.source).unwrap_or_else(|diagnostics| {
        panic!(
            "confirmed inline example must parse, diagnostics: {}",
            diagnostics
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        )
    });

    assert!(
        !CONFIRMED_SPEC_EXAMPLES.contains(": boolean"),
        "the confirmed 1.4 example uses the removed lowercase primitive; the fixture must use `Boolean`"
    );
}
