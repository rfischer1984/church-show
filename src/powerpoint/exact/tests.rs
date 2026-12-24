use super::*;

fn fixture() -> Job {
    let root = std::env::temp_dir().join(format!(
        "church-show-exact-fixture-{}",
        crate::doc::new_id()
    ));
    fs::create_dir(&root).unwrap();
    let fixture = Job {
        input: root.join("fixture.pptx"),
        images: root.join("images"),
        root,
    };
    fs::create_dir(&fixture.images).unwrap();
    fs::write(&fixture.input, b"fixture presentation bytes").unwrap();
    fixture
}

fn picture(path: &Path) {
    image::save_buffer(path, &[255, 20, 40], 1, 1, image::ColorType::Rgb8).unwrap();
}

#[test]
fn extensions_and_source_indices() {
    assert!(matches!(Format::parse(".PPTX"), Some(Format::Pptx)));
    assert!(matches!(Format::parse("ppt"), Some(Format::Ppt)));
    assert!(matches!(Format::parse("KEY"), Some(Format::Key)));
    assert!(!super::super::available("pptm"));
    assert_eq!(source_slide_index(Path::new("slide-000003.png")), Some(3));
    assert_eq!(
        source_slide_index(Path::new("slide-1000000.png")),
        Some(1_000_000)
    );
    assert_eq!(source_slide_index(Path::new("slide-000000.png")), None);
    assert_eq!(source_slide_index(Path::new("Slide3.png")), None);
}

#[test]
fn staging_copies_a_package_and_removes_only_the_copy() {
    let fixture = fixture();
    let source = fixture.root.join("source with ' quotes.key");
    fs::create_dir_all(source.join("Data")).unwrap();
    fs::write(source.join("Data/data"), b"unchanged").unwrap();
    let job = Job::stage(&source, Format::Key, &fixture.root).unwrap();
    let root = job.root.clone();
    fs::write(job.input.join("Data/data"), b"staged change").unwrap();
    drop(job);
    assert!(!root.exists());
    assert_eq!(fs::read(source.join("Data/data")).unwrap(), b"unchanged");
}

#[cfg(unix)]
#[test]
fn rejects_symlinks_inside_a_keynote_package() {
    let fixture = fixture();
    let source = fixture.root.join("linked.key");
    fs::create_dir(&source).unwrap();
    std::os::unix::fs::symlink(&fixture.input, source.join("linked")).unwrap();
    assert!(Job::stage(&source, Format::Key, &fixture.root).is_err());
    assert_eq!(fs::read_dir(&fixture.root).unwrap().count(), 3);
}

#[test]
fn publishes_source_order_with_gaps_and_rejects_corrupt_images() {
    let fixture = fixture();
    let output = fixture.root.join("output");
    for index in [10, 1, 3] {
        picture(&slide_path(&fixture.images, index));
    }
    let path = slide_path(&fixture.images, 5);
    fs::write(&path, b"truncated png").unwrap();
    assert!(fixture.publish(&output).is_err());
    assert!(!output.exists());
    fs::remove_file(path).unwrap();
    let paths = fixture.publish(&output).unwrap();
    assert_eq!(
        paths
            .iter()
            .map(|path| source_slide_index(path).unwrap())
            .collect::<Vec<_>>(),
        [1, 3, 10]
    );
}

#[test]
fn a_filename_conflict_rolls_back_new_images() {
    let fixture = fixture();
    let output = fixture.root.join("output");
    fs::create_dir(&output).unwrap();
    picture(&slide_path(&fixture.images, 1));
    picture(&slide_path(&fixture.images, 3));
    let owned = slide_path(&output, 3);
    fs::write(&owned, b"existing").unwrap();
    assert!(fixture.publish(&output).is_err());
    assert!(!slide_path(&output, 1).exists());
    assert_eq!(fs::read(owned).unwrap(), b"existing");
}

#[test]
fn report_requires_strictly_increasing_one_based_slide_numbers() {
    assert_eq!(indices("1\r\n3\r\n13\r\n").unwrap(), [1, 3, 13]);
    assert!(indices("\n").unwrap().is_empty());
    for bad in ["0\n1", "3\n3", "3\n1", "1\nwarning"] {
        assert!(indices(bad).is_err());
    }
}

#[cfg(unix)]
#[test]
fn times_out_and_reaps_only_the_helper() {
    let fixture = fixture();
    let mut command = Command::new("/bin/sh");
    command.args(["-c", "while :; do :; done"]);
    let error = fixture
        .run(&mut command, Duration::from_millis(70), "Fixture")
        .unwrap_err();
    assert!(error.to_string().contains("took too long"));
}
