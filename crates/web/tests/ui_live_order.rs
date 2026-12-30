//! A failed live update still restores what the person had open (docs/BOARD.md).

use std::path::Path;

#[test]
fn live_update_restores_even_when_area_or_times_fail() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let js = std::fs::read_to_string(dir.join("assets/board.js")).unwrap();
    let apply = js
        .split_once("function apply(html) {")
        .unwrap()
        .1
        .split_once("\n}\n")
        .unwrap()
        .0;
    let at = |needle: &str| {
        apply
            .find(needle)
            .unwrap_or_else(|| panic!("missing {needle} in apply()"))
    };
    let order = [
        "live.replaceChildren(tpl.content);",
        "applyArea();",
        "paintTimes();",
        "restore(old, live);",
        "animate(old, live);",
        "highlight(old, live);",
        "loadedAt = Date.now();",
    ];
    for pair in order.windows(2) {
        assert!(at(pair[0]) < at(pair[1]), "{pair:?} out of order:\n{apply}");
    }
    assert_eq!(apply.matches("restore(old, live)").count(), 1);
    let try_at = at("  try {");
    let finally_at = at("  } finally {");
    let end_finally = apply[finally_at..]
        .find("\n  }\n")
        .map(|i| finally_at + i)
        .expect("close of finally block");
    assert!(
        try_at < at("    applyArea();") && at("    paintTimes();") < finally_at,
        "applyArea and paintTimes must stand inside try:\n{apply}"
    );
    assert!(
        finally_at < at("    restore(old, live);") && at("    restore(old, live);") < end_finally,
        "restore must stand inside finally:\n{apply}"
    );
    assert!(
        end_finally < at("  animate(old, live);"),
        "animate, highlight and loadedAt stay after finally:\n{apply}"
    );
    let why = &apply[..try_at];
    assert!(
        why.contains("applyArea") && why.contains("hidden") && why.contains("scroll"),
        "comment must explain why restore follows applyArea:\n{apply}"
    );
    assert!(
        js.contains("try { apply(JSON.parse(e.data)); } catch (_) { /* keep the last board */ }")
    );
}
