use termosaic::{Doc, OpaqueWriter};

fn route(writer: &mut OpaqueWriter, doc: &Doc) {
    writer.doc(doc).unwrap();
}

fn main() {}
