#![allow(clippy::result_large_err)]

use sv_adapters::discovery::locale_compare;

#[test]
fn locale_compare_orders_like_node_localecompare() {
    let golden: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/collation.json")).unwrap();
    let mut words: Vec<String> = golden["input"]
        .as_array()
        .unwrap()
        .iter()
        .map(|word| word.as_str().unwrap().to_string())
        .collect();
    words.sort_by(|left, right| locale_compare(left, right));
    let expected: Vec<String> = golden["sorted"]
        .as_array()
        .unwrap()
        .iter()
        .map(|word| word.as_str().unwrap().to_string())
        .collect();
    assert_eq!(words, expected);
}
