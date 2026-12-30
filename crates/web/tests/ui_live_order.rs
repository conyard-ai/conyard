//! Live updates restore the person's view before anything that can fail (docs/BOARD.md).

use std::path::Path;

#[test]
fn apply_restores_before_area_and_times_and_keeps_the_visual_order() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let js = std::fs::read_to_string(dir.join("assets/board.js")).unwrap();
    let (_, after) = js.split_once("function apply(html) {").unwrap();
    let (body, _) = after.split_once("\n}").unwrap();

    let code: Vec<&str> = body
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("//"))
        .collect();
    let pos = |call: &str| {
        code.iter()
            .position(|l| *l == call)
            .unwrap_or_else(|| panic!("apply() lacks {call}:\n{body}"))
    };
    assert_eq!(
        pos("restore(old, live);"),
        pos("live.replaceChildren(tpl.content);") + 1,
        "restore must come directly after replaceChildren:\n{body}"
    );
    let order = [
        "restore(old, live);",
        "applyArea();",
        "paintTimes();",
        "animate(old, live);",
        "highlight(old, live);",
        "loadedAt = Date.now();",
    ];
    let positions: Vec<usize> = order.iter().map(|call| pos(call)).collect();
    assert!(
        positions.windows(2).all(|w| w[0] < w[1]),
        "wrong call order in apply():\n{body}"
    );
}
