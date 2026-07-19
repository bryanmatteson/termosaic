use termosaic::{Doc, MachineTextWriter};

fn route(writer: &mut MachineTextWriter, doc: &Doc) {
    writer.doc(doc).unwrap();
}

fn main() {}
