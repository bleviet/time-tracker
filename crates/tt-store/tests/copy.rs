mod common;

use std::fs;

use common::{Scratch, snapshot};
use rusqlite::Connection;
use tt_store::copy_database;

#[test]
fn the_copy_holds_every_row_and_the_source_stays_byte_for_byte() {
    let scratch = Scratch::new("copy-rows");
    let source = scratch.input("seed.sqlite");
    let before = fs::read(&source).unwrap();
    let copy = scratch.path("copy.db");

    copy_database(&source, &copy).unwrap();

    assert_eq!(snapshot(&copy), snapshot(&source));
    assert_eq!(fs::read(&source).unwrap(), before);
    let names: Vec<_> = fs::read_dir(&scratch.0)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names.len(), 2, "no journal beside the source: {names:?}");
}

#[test]
fn a_copy_during_another_programs_write_holds_the_committed_rows() {
    let scratch = Scratch::new("copy-busy");
    let source = scratch.input("seed.sqlite");
    let committed = snapshot(&source);
    let writer = Connection::open(&source).unwrap();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    writer
        .execute(
            "UPDATE tasks SET name = 'not yet committed' WHERE id = 1",
            [],
        )
        .unwrap();

    let copy = scratch.path("copy.db");
    copy_database(&source, &copy).unwrap();
    writer.execute_batch("COMMIT").unwrap();

    assert_eq!(snapshot(&copy), committed);
    assert_ne!(snapshot(&source), committed);
}

#[test]
fn copying_onto_an_existing_file_fails() {
    let scratch = Scratch::new("copy-exists");
    let source = scratch.input("seed.sqlite");
    let copy = scratch.path("copy.db");
    fs::write(&copy, "not empty").unwrap();
    assert!(copy_database(&source, &copy).is_err());
    assert_eq!(fs::read(&copy).unwrap(), b"not empty");
}
