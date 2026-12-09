//! Converts a Polygon problem package into a PCMS3 problem package.
//!
//! Reads `problem.xml` from a package directory or `.zip` and copies the
//! tests, checker, validator and main solution. The package must already
//! contain its tests and answers (Polygon's "full" package).
//!
//! Not supported: interactive problems, problems that read or write named
//! files, test groups and points, statements.

use std::fs;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail};
use pcms_judge::{Problem, ProblemMeta};
use roxmltree::{Document, Node};

/// What an import produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub name: String,
    pub tests: usize,
    pub pretests: Option<usize>,
    pub checker: Option<String>,
    pub validator: Option<String>,
    pub solution: Option<String>,
    /// Things in the package that were ignored or look unusual.
    pub warnings: Vec<String>,
}

struct TestSet {
    name: String,
    time_limit_ms: u64,
    memory_limit_bytes: u64,
    /// (input, answer) paths relative to the package root.
    tests: Vec<(String, String)>,
}

fn child<'a>(node: Node<'a, 'a>, tag: &str) -> Option<Node<'a, 'a>> {
    node.children().find(|n| n.has_tag_name(tag))
}

fn child_text<'a>(node: Node<'a, 'a>, tag: &str) -> Result<&'a str> {
    child(node, tag)
        .and_then(|n| n.text())
        .map(str::trim)
        .with_context(|| format!("<{}> has no <{tag}>", node.tag_name().name()))
}

fn child_number(node: Node<'_, '_>, tag: &str) -> Result<u64> {
    let text = child_text(node, tag)?;
    text.parse()
        .with_context(|| format!("<{tag}> is not a number: `{text}`"))
}

/// Expands a printf-style test path pattern such as `tests/%02d`.
fn expand_pattern(pattern: &str, number: usize) -> Result<String> {
    let Some(start) = pattern.find('%') else {
        bail!("test path pattern `{pattern}` has no %d");
    };
    let spec = &pattern[start + 1..];
    let Some(end) = spec.find('d') else {
        bail!("test path pattern `{pattern}` is not supported");
    };
    let flags = &spec[..end];
    let width: usize = match flags.strip_prefix('0') {
        Some(digits) if !digits.is_empty() => digits.parse().ok(),
        None if flags.is_empty() => Some(0),
        _ => None,
    }
    .with_context(|| format!("test path pattern `{pattern}` is not supported"))?;
    Ok(format!(
        "{}{number:0width$}{}",
        &pattern[..start],
        &spec[end + 1..]
    ))
}

/// Resolves a path from `problem.xml`, refusing anything that would leave
/// the package directory.
fn inside(root: &Path, relative: &str) -> Result<PathBuf> {
    let path = Path::new(relative);
    if relative.is_empty() || !path.components().all(|c| matches!(c, Component::Normal(_))) {
        bail!("package refers to a path outside itself: `{relative}`");
    }
    Ok(root.join(path))
}

fn parse_testset(node: Node<'_, '_>) -> Result<TestSet> {
    let name = node.attribute("name").unwrap_or("tests").to_string();
    let count = child_number(node, "test-count")? as usize;
    let inputs = child_text(node, "input-path-pattern")?;
    let answers = child_text(node, "answer-path-pattern")?;
    let tests = (1..=count)
        .map(|n| Ok((expand_pattern(inputs, n)?, expand_pattern(answers, n)?)))
        .collect::<Result<Vec<_>>>()
        .with_context(|| format!("in testset `{name}`"))?;
    Ok(TestSet {
        time_limit_ms: child_number(node, "time-limit")?,
        memory_limit_bytes: child_number(node, "memory-limit")?,
        name,
        tests,
    })
}

/// Copies the source an asset element points to into `out` under `stem`,
/// keeping its extension. Returns the new file name.
fn copy_source(root: &Path, out: &Path, asset: Node<'_, '_>, stem: &str) -> Result<String> {
    let relative = child(asset, "source")
        .and_then(|source| source.attribute("path"))
        .with_context(|| format!("<{}> has no source path", asset.tag_name().name()))?;
    let from = inside(root, relative)?;
    let name = match from.extension().and_then(|e| e.to_str()) {
        Some(extension) => format!("{stem}.{extension}"),
        None => stem.to_string(),
    };
    fs::copy(&from, out.join(&name)).with_context(|| format!("copying {}", from.display()))?;
    Ok(name)
}

/// Imports the Polygon package at `package` (a directory or a `.zip`) into
/// the new directory `out`.
pub fn import(package: &Path, out: &Path) -> Result<Summary> {
    if package.is_file() {
        let unpacked = tempfile::Builder::new().prefix("pcms-polygon-").tempdir()?;
        let file =
            fs::File::open(package).with_context(|| format!("opening {}", package.display()))?;
        // `extract` refuses entries that would land outside the directory.
        zip::ZipArchive::new(file)
            .and_then(|mut archive| archive.extract(unpacked.path()))
            .with_context(|| format!("unpacking {}", package.display()))?;
        return import_dir(unpacked.path(), out);
    }
    import_dir(package, out)
}

fn import_dir(root: &Path, out: &Path) -> Result<Summary> {
    let existed = out.exists();
    let result = convert(root, out);
    if result.is_err() && !existed {
        // Do not leave a half-written package behind.
        let _ = fs::remove_dir_all(out);
    }
    result
}

fn convert(root: &Path, out: &Path) -> Result<Summary> {
    let xml_path = root.join("problem.xml");
    let xml =
        fs::read_to_string(&xml_path).with_context(|| format!("reading {}", xml_path.display()))?;
    let document =
        Document::parse(&xml).with_context(|| format!("parsing {}", xml_path.display()))?;
    let problem = document.root_element();
    if !problem.has_tag_name("problem") {
        bail!("{} is not a Polygon problem descriptor", xml_path.display());
    }
    let mut warnings = Vec::new();

    let names: Vec<Node<'_, '_>> = child(problem, "names")
        .map(|names| {
            names
                .children()
                .filter(|n| n.has_tag_name("name"))
                .collect()
        })
        .unwrap_or_default();
    let name = names
        .iter()
        .find(|n| n.attribute("language") == Some("english"))
        .or(names.first())
        .and_then(|n| n.attribute("value"))
        .or(problem.attribute("short-name"))
        .context("the problem has no name")?
        .to_string();

    let judging = child(problem, "judging").context("problem.xml has no <judging>")?;
    for attribute in ["input-file", "output-file"] {
        if judging
            .attribute(attribute)
            .is_some_and(|file| !file.is_empty())
        {
            bail!("problems that use named input or output files are not supported");
        }
    }
    let assets = child(problem, "assets");
    if assets.and_then(|a| child(a, "interactor")).is_some() {
        bail!("interactive problems are not supported");
    }

    let mut testsets = judging
        .children()
        .filter(|n| n.has_tag_name("testset"))
        .map(parse_testset)
        .collect::<Result<Vec<_>>>()?;
    let Some(main_index) = testsets.iter().position(|t| t.name == "tests") else {
        bail!("problem.xml has no testset named `tests`");
    };
    let main = testsets.remove(main_index);
    let pretests = testsets
        .iter()
        .position(|t| t.name == "pretests")
        .map(|index| testsets.remove(index));
    for ignored in &testsets {
        warnings.push(format!("testset `{}` was ignored", ignored.name));
    }
    if let Some(pretests) = &pretests
        && (pretests.time_limit_ms != main.time_limit_ms
            || pretests.memory_limit_bytes != main.memory_limit_bytes)
    {
        warnings.push("pretests have different limits; the limits of `tests` are used".into());
    }

    // Pretests come first, so that they are a prefix of the system tests.
    let pretest_count = pretests.as_ref().map(|p| p.tests.len());
    let all_tests: Vec<&(String, String)> = pretests
        .iter()
        .flat_map(|p| &p.tests)
        .chain(&main.tests)
        .collect();
    if all_tests.is_empty() {
        bail!("the package has no tests");
    }

    if out.exists()
        && fs::read_dir(out)
            .map(|mut d| d.next().is_some())
            .unwrap_or(true)
    {
        bail!(
            "{} already exists and is not an empty directory",
            out.display()
        );
    }
    let tests_dir = out.join("tests");
    fs::create_dir_all(&tests_dir).with_context(|| format!("creating {}", tests_dir.display()))?;

    let width = all_tests.len().to_string().len().max(2);
    for (index, (input, answer)) in all_tests.iter().enumerate() {
        let name = format!("{:0width$}", index + 1);
        for (relative, target) in [(input, name.clone()), (answer, format!("{name}.a"))] {
            let from = inside(root, relative)?;
            if !from.is_file() {
                bail!(
                    "the package has no file {relative}; export the full package, which \
                     includes generated tests and answers"
                );
            }
            fs::copy(&from, tests_dir.join(target))
                .with_context(|| format!("copying {}", from.display()))?;
        }
    }

    let mut checker = None;
    let mut validator = None;
    let mut solution = None;
    if let Some(assets) = assets {
        if let Some(node) = child(assets, "checker") {
            if node.attribute("type").is_some_and(|kind| kind != "testlib") {
                warnings.push("the checker is not a testlib checker and may not work".into());
            }
            checker = Some(copy_source(root, out, node, "check")?);
        }
        let validators: Vec<Node<'_, '_>> = child(assets, "validators")
            .map(|v| {
                v.children()
                    .filter(|n| n.has_tag_name("validator"))
                    .collect()
            })
            .unwrap_or_default();
        if let Some(node) = validators.first() {
            validator = Some(copy_source(root, out, *node, "validator")?);
        }
        if validators.len() > 1 {
            warnings.push("only the first validator was imported".into());
        }
        let main_solution = child(assets, "solutions").and_then(|solutions| {
            solutions
                .children()
                .find(|n| n.has_tag_name("solution") && n.attribute("tag") == Some("main"))
        });
        if let Some(node) = main_solution {
            solution = Some(copy_source(root, out, node, "solution")?);
        }
    }
    if checker.is_none() {
        warnings.push("no checker; output will be compared token by token".into());
    }
    if solution.is_none() {
        warnings.push("no main solution; the problem cannot be hacked".into());
    }

    // Headers the checker and validator may include.
    let files = root.join("files");
    if files.is_dir() {
        for entry in fs::read_dir(&files)? {
            let path = entry?.path();
            if path.is_file() && path.extension().is_some_and(|e| e == "h") {
                fs::create_dir_all(out.join("files"))?;
                fs::copy(
                    &path,
                    out.join("files")
                        .join(path.file_name().expect("has a name")),
                )?;
            }
        }
    }

    let meta = ProblemMeta {
        name: name.clone(),
        time_limit_ms: main.time_limit_ms,
        memory_limit_mb: main.memory_limit_bytes.div_ceil(1 << 20),
        pretests: pretest_count,
        checker: checker.clone(),
        validator: validator.clone(),
        solution: solution.clone(),
    };
    fs::write(out.join("problem.toml"), toml::to_string(&meta)?)?;

    // The result must load as a PCMS3 problem.
    let loaded = Problem::load(out).context("the imported package is not valid")?;
    Ok(Summary {
        name,
        tests: loaded.tests.len(),
        pretests: pretest_count,
        checker,
        validator,
        solution,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns() {
        assert_eq!(expand_pattern("tests/%02d", 7).unwrap(), "tests/07");
        assert_eq!(expand_pattern("tests/%02d.a", 123).unwrap(), "tests/123.a");
        assert_eq!(expand_pattern("t%d.in", 5).unwrap(), "t5.in");
        assert_eq!(expand_pattern("%03d", 5).unwrap(), "005");
        assert!(expand_pattern("tests/01", 1).is_err());
        assert!(expand_pattern("tests/%s", 1).is_err());
        assert!(expand_pattern("tests/%-2d", 1).is_err());
    }

    #[test]
    fn paths_must_stay_inside_the_package() {
        let root = Path::new("/pkg");
        assert_eq!(
            inside(root, "files/check.cpp").unwrap(),
            Path::new("/pkg/files/check.cpp")
        );
        assert!(inside(root, "../secret").is_err());
        assert!(inside(root, "/etc/passwd").is_err());
        assert!(inside(root, "a/../../b").is_err());
        assert!(inside(root, "").is_err());
    }
}
