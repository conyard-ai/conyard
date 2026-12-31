//! A card says who reads its code now (docs/BOARD.md).

use conyard_engine::{overview, queue};
use conyard_web::view::board;

#[test]
fn a_reader_with_html_signs_is_shown_as_text() {
    let name = "<b>alice</b> & <script>alert(1)</script>";
    let data = overview::Overview {
        cards: vec![overview::Card {
            id: 1,
            state: queue::State::Review,
            code_review: Some(queue::CodeReview::Waiting),
            changed_at: 1000,
            waiting: Some(120),
            reading: Some((name.into(), 940)),
            ..Default::default()
        }],
        workers: Vec::new(),
        broken: Vec::new(),
    };
    let html = board::page(&data).unwrap();
    assert!(
        html.contains("&#60;b&#62;alice&#60;/b&#62; &#38; &#60;script&#62;alert(1)&#60;/script&#62; is reading the code, 3 min"),
        "{html}"
    );
    assert!(!html.contains("<b>alice</b>"));
    assert!(!html.contains("<script>alert(1)</script>"));
    assert!(!html.contains("code not reviewed"));
}
