//! Imports the Polygon-layout example package and judges against the
//! result. Needs `bwrap` and `g++` on the host.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use pcms_core::{Stage, Verdict};
use pcms_judge::{HackOutcome, Languages, Problem, hack, judge};
use pcms_polygon::import;

fn examples() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples")
}

fn package() -> PathBuf {
    examples().join("polygon/aplusb")
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let target = to.join(path.file_name().unwrap());
        if path.is_dir() {
            copy_tree(&path, &target);
        } else {
            fs::copy(&path, &target).unwrap();
        }
    }
}

fn zip_tree(writer: &mut zip::ZipWriter<fs::File>, root: &Path, dir: &Path) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            zip_tree(writer, root, &path);
        } else {
            let name = path.strip_prefix(root).unwrap().to_str().unwrap();
            writer
                .start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(&fs::read(&path).unwrap()).unwrap();
        }
    }
}

#[test]
fn imported_package_judges_and_hacks_like_a_native_one() {
    let work = tempfile::tempdir().unwrap();
    let out = work.path().join("aplusb");
    let summary = import(&package(), &out).unwrap();

    assert_eq!(summary.name, "A + B");
    assert_eq!(summary.tests, 5);
    assert_eq!(summary.pretests, Some(2));
    assert_eq!(summary.checker.as_deref(), Some("check.cpp"));
    assert_eq!(summary.validator.as_deref(), Some("validator.cpp"));
    assert_eq!(summary.solution.as_deref(), Some("solution.cpp"));
    assert!(summary.warnings.is_empty(), "{:?}", summary.warnings);

    let problem = Problem::load(&out).unwrap();
    assert_eq!(problem.meta.time_limit_ms, 1000);
    assert_eq!(problem.meta.memory_limit_mb, 256);
    // Pretests come first: the second pretest differs from the second test.
    assert_eq!(
        fs::read_to_string(&problem.tests[1].input).unwrap(),
        "7 8\n"
    );
    assert_eq!(
        fs::read_to_string(&problem.tests[3].input).unwrap(),
        "-5 5\n"
    );

    let languages = Languages::builtin();
    let solutions = examples().join("solutions");
    let ok = judge(
        &problem,
        &languages,
        &solutions.join("ok.cpp"),
        Stage::System,
    )
    .unwrap();
    assert_eq!(ok.verdict, Verdict::Accepted);
    assert_eq!(ok.tests.len(), 5);

    let overflow = solutions.join("overflow.cpp");
    let pretests = judge(&problem, &languages, &overflow, Stage::Pretests).unwrap();
    assert_eq!(pretests.verdict, Verdict::Accepted);
    assert_eq!(pretests.tests.len(), 2);
    let system = judge(&problem, &languages, &overflow, Stage::System).unwrap();
    assert_eq!(system.failed_test, Some(5));

    let hacked = hack(
        &problem,
        &languages,
        &overflow,
        &examples().join("hacks/overflow.txt"),
    )
    .unwrap();
    assert!(
        matches!(hacked, HackOutcome::Successful { .. }),
        "{hacked:?}"
    );
}

#[test]
fn imports_from_a_zip() {
    let work = tempfile::tempdir().unwrap();
    let archive = work.path().join("aplusb.zip");
    let mut writer = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
    zip_tree(&mut writer, &package(), &package());
    writer.finish().unwrap();

    let summary = import(&archive, &work.path().join("out")).unwrap();
    assert_eq!(summary.tests, 5);
    assert_eq!(summary.pretests, Some(2));
}

#[test]
fn refuses_to_write_into_a_non_empty_directory() {
    let work = tempfile::tempdir().unwrap();
    fs::write(work.path().join("existing"), "x").unwrap();
    let error = import(&package(), work.path()).unwrap_err();
    assert!(
        error.to_string().contains("not an empty directory"),
        "{error}"
    );
    assert!(!work.path().join("problem.toml").exists());
}

#[test]
fn rejects_what_it_cannot_represent() {
    let work = tempfile::tempdir().unwrap();
    let cases = [
        (
            "input-file=\"\"",
            "input-file=\"sum.in\"",
            "named input or output files",
        ),
        (
            "<validators>",
            "<interactor><source path=\"files/i.cpp\"/></interactor><validators>",
            "interactive",
        ),
        (
            "path=\"files/check.cpp\"",
            "path=\"../../check.cpp\"",
            "outside itself",
        ),
        (
            "<test-count>3</test-count>",
            "<test-count>4</test-count>",
            "full package",
        ),
    ];
    for (index, (from, to, expected)) in cases.into_iter().enumerate() {
        let copy = work.path().join(format!("package-{index}"));
        copy_tree(&package(), &copy);
        let xml = fs::read_to_string(copy.join("problem.xml")).unwrap();
        assert!(xml.contains(from), "fixture no longer contains {from}");
        fs::write(copy.join("problem.xml"), xml.replacen(from, to, 1)).unwrap();

        let error = import(&copy, &work.path().join(format!("out-{index}"))).unwrap_err();
        assert!(
            format!("{error:#}").contains(expected),
            "case {index}: {error:#}"
        );
        assert!(
            !work.path().join(format!("out-{index}")).exists(),
            "case {index} left files"
        );
    }
}
