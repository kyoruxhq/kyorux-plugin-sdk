#[test]
fn attributes_name_the_problem() {
    trybuild::TestCases::new().compile_fail("tests/ui/*.rs");
}
