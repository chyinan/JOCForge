use std::{env, fs, io::Write, path::Path};

const BUNDLES: &[&str] = &[
    "ADM-F03W-APPROVED-PROVIDER-BUNDLE-V1",
    "F01B-F03W-COLD-STATE-ASSETS-V1",
    "METER-APPROVED-PARAMETER-ASSETS-V1",
    "METER-PROVIDER-SET-IDENTITY-APPLICATION-V1",
    "F04-RECEIVER-APPROVED-PARAMETERS-V1",
];

fn main() -> std::io::Result<()> {
    let manifest_dir =
        Path::new(&env::var("CARGO_MANIFEST_DIR").expect("Cargo sets CARGO_MANIFEST_DIR"))
            .to_path_buf();
    let assets = manifest_dir.join("assets");
    verify_repository_copy(&manifest_dir, &assets)?;
    let out =
        Path::new(&env::var_os("OUT_DIR").expect("Cargo sets OUT_DIR")).join("provider_assets.rs");
    let mut index = fs::File::create(out)?;
    writeln!(index, "&[")?;
    let mut files = Vec::new();
    for bundle in BUNDLES {
        let path = assets.join(bundle);
        if !path.is_dir() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("missing packaged provider bundle {}", path.display()),
            ));
        }
        collect_files(&path, &mut files)?;
    }
    files.sort();
    for path in files {
        let relative = path
            .strip_prefix(&assets)
            .expect("provider asset is below assets")
            .to_str()
            .expect("provider asset path is utf-8")
            .replace('\\', "/");
        println!("cargo:rerun-if-changed={}", path.display());
        writeln!(
            index,
            "({relative:?}, include_bytes!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/assets/{relative}\"))),"
        )?;
    }
    writeln!(index, "]")
}

fn collect_files(directory: &Path, files: &mut Vec<std::path::PathBuf>) -> std::io::Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            collect_files(&path, files)?;
        } else if entry.file_type()?.is_file() {
            files.push(path);
        }
    }
    Ok(())
}

/// In a checkout, the packaged bundles are the encode inputs and must stay
/// byte-identical to the supplement packages. A published build has no
/// supplement tree and uses the files carried by this crate.
fn verify_repository_copy(manifest_dir: &Path, assets: &Path) -> std::io::Result<()> {
    let supplements = manifest_dir.join("../../outputs/IMPLEMENTER_SUPPLEMENTS");
    if !supplements.join(BUNDLES[0]).is_dir() {
        return Ok(());
    }
    for bundle in BUNDLES {
        let packaged = assets.join(bundle);
        let source = supplements.join(bundle);
        let mut packaged_files = Vec::new();
        let mut source_files = Vec::new();
        collect_files(&packaged, &mut packaged_files)?;
        collect_files(&source, &mut source_files)?;
        let packaged_rel = relative_set(&packaged, &packaged_files);
        let source_rel = relative_set(&source, &source_files);
        if packaged_rel != source_rel {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("packaged provider bundle {bundle} does not match the supplement package"),
            ));
        }
        for relative in packaged_rel {
            let left = fs::read(packaged.join(&relative))?;
            let right = fs::read(source.join(&relative))?;
            if left != right {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!(
                        "provider asset {bundle}/{relative} differs from the supplement package"
                    ),
                ));
            }
        }
    }
    Ok(())
}

fn relative_set(root: &Path, files: &[std::path::PathBuf]) -> Vec<String> {
    let mut relative = files
        .iter()
        .map(|path| {
            path.strip_prefix(root)
                .expect("file is below its bundle")
                .to_str()
                .expect("provider asset path is utf-8")
                .replace('\\', "/")
        })
        .collect::<Vec<_>>();
    relative.sort();
    relative
}
