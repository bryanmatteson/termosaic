#[test]
fn nonhuman_writers_cannot_route_documents() {
    let tests = trybuild::TestCases::new();
    tests.compile_fail("tests/ui/machine_writer_document.rs");
    tests.compile_fail("tests/ui/opaque_writer_document.rs");
}
