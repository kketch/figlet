use figlet_core::{parse, to_js};

#[test]
fn plans_and_ui_are_exported_by_name() {
    let source = "@mode plan delete\n= log\n@mode plan\n= log\n@mode ui\np Hi\n";
    let js = to_js(&parse(source).unwrap());
    assert!(js.contains("export { run0 as delete };"));
    assert!(js.contains("export { run1 as plan };"));
    assert!(js.contains("export { render2 as ui };"));
}
