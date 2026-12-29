//! Compare a read-only sizing policy with one pre-created write-only file.
//! The executable is a disposable stream fixture, never an installed tool.

#[cfg(target_arch = "aarch64")]
#[test]
#[ignore = "local C++ compiler and isolated synthetic output stream"]
fn socket_policy_quantizer_output_command() -> Result<(), Box<dyn std::error::Error>> {
    let status = std::process::Command::new(rlq_vault::fsx::trusted_worker_path()?)
        .args([
            "--ignored",
            "--exact",
            "supervision::probe::quantizer::output_test::stream_worker",
        ])
        .env("RLQ_STREAM_TEST_PARENT", std::process::id().to_string())
        .status()?;
    assert_eq!(status.code(), Some(73));
    Ok(())
}

#[cfg(target_arch = "aarch64")]
#[test]
#[ignore = "private stream fixture with irreversible process limits"]
fn stream_worker() -> Result<(), Box<dyn std::error::Error>> {
    use super::*;
    let Some(pid) = std::env::var_os("RLQ_STREAM_TEST_PARENT") else {
        return Ok(());
    };
    assert_eq!(
        pid,
        std::ffi::OsString::from(
            rustix::process::getppid()
                .ok_or_else(|| io::Error::from(io::ErrorKind::PermissionDenied))?
                .as_raw_nonzero()
                .to_string()
        )
    );
    use rlq_vault::fsx::{QuantizerOutput, SessionTree};

    let source = br#"
#include <cerrno>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <fcntl.h>
#include <fstream>
#include <sys/stat.h>
#include <signal.h>
#include <sys/resource.h>
#include <unistd.h>

static bool denied(int result) {
    return result == -1 && (errno == EPERM || errno == EACCES);
}

int main(int argc, char **argv) {
    struct rlimit bound;
    if (getrlimit(RLIMIT_FSIZE, &bound) || bound.rlim_cur != 4096 || bound.rlim_max != 4096) return 11;
    if (argc != 6 || getenv("HOME")) return 1;
    const char *output = argv[3], *sibling = argv[4];
    for (int i = 1; i <= 2; ++i) {
        int input = open(argv[i], O_RDONLY);
        char byte;
        if (input < 0 || read(input, &byte, 1) != 1 || close(input)) return 2;
        if (!denied(open(argv[i], O_WRONLY))) return 3;
    }
    if (!denied(open(output, O_RDONLY)) || !denied(open(output, O_RDWR))) return 4;
    if (!denied(open(sibling, O_WRONLY | O_CREAT | O_EXCL, 0600))) return 5;
    if (!denied(open("private", O_RDONLY)) || !denied(open("private", O_WRONLY))) return 6;
    if (!denied(chmod(output, 0700)) || !denied(rename(output, sibling)) ||
        !denied(unlink(output))) return 7;
    // A binary output stream must open the existing file and rewrite a header.
    std::ofstream out(output, std::ios::binary);
    if (!strcmp(argv[5], "sizing")) return out.is_open() ? 8 : 0;
    if (!out.is_open()) return 9;
    out.write("....payload-data", 16);
    out.seekp(0);
    out.write("HEAD", 4);
    out.close();
    if (!out.good()) return 10;
    if (signal(SIGXFSZ, SIG_IGN) == SIG_ERR) return 12;
    int fd = open(output, O_WRONLY);
    if (fd < 0 || pwrite(fd, "!", 1, 4096) != -1 || errno != EFBIG || close(fd)) return 13;
    return 0;
}
"#;

    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).map_err(|_| io::Error::from(io::ErrorKind::Other))?;
    let name = format!("stream-{}", rlq_vault::records::digest(&nonce));
    let tmp = std::env::temp_dir().canonicalize()?;
    let home = Directory::absolute(&tmp)?.mkdir(&name)?;
    let root = tmp.join(name);
    home.put_new("stream.cpp", source)?;
    home.put_new("private", b"private")?;
    home.put_new("imatrix.gguf", b"matrix")?;
    home.put_new("original model.gguf", b"original")?;
    assert!(
        Command::new("/usr/bin/clang++")
            .current_dir(&root)
            .args(["-std=c++17", "stream.cpp", "-o", "stream"])
            .status()?
            .success()
    );
    let mut tree = SessionTree::new(&home)?;
    let path = root.join(tree.name());
    let file = home.read("stream")?;
    let expected = Stamp::read(&file)?;
    let digest = rlq_vault::records::digest(&std::fs::read(root.join("stream"))?);
    let leaf = "llama-quantize";
    tree.copy(leaf, file, expected, &digest, || false)?;
    tree.arm_session_quantizer(&path, leaf, tree.data_stamp(leaf)?, &digest, || false)?;
    let program = path.join(leaf);
    let model = root.join("original model.gguf");
    let matrix = root.join("imatrix.gguf");
    let original = Stamp::read(&home.read("original model.gguf")?)?;
    let calibration = Stamp::read(&home.read("imatrix.gguf")?)?;
    let mut output = QuantizerOutput::new(&home, &root, 4096)?;
    let sibling = output.path().with_extension("tmp");
    let empty = Stamp::read(&std::fs::File::open(output.path())?)?;
    assert_eq!(empty.len, 0);

    limit::restrict(output.limit())?;
    for writable in [false, true] {
        let mut assets = grants(&model, original, Some((&matrix, calibration)), &[])?;
        if writable {
            add_output(&mut assets, &output)?;
        }
        let mut cmd = Command::new("/usr/bin/sandbox-exec");
        cmd.env_clear().env("LC_ALL", "C").current_dir(&root);
        for (key, file) in [("RLQ_PROGRAM=", &program), ("RLQ_INPUT=", &model)] {
            let mut assignment = OsString::from(key);
            assignment.push(file);
            cmd.arg("-D").arg(assignment);
        }
        let mut profile = include_str!("quantizer.sb").to_owned();
        add_permissions(&mut cmd, &mut profile, &assets);
        cmd.arg("-p")
            .arg(profile)
            .arg(&program)
            .arg(&model)
            .arg(&matrix)
            .arg(output.path())
            .arg(&sibling)
            .arg(if writable { "output" } else { "sizing" });
        crate::supervision::quantizer_child::capture(&mut cmd, Duration::from_secs(30), || {
            output.verify().map_err(|e| io::Error::from(e.0))
        })?;
        assert!(!sibling.try_exists()?);
        assert_eq!(Stamp::read(&home.read("original model.gguf")?)?, original);
        assert_eq!(Stamp::read(&home.read("imatrix.gguf")?)?, calibration);
        assert_eq!(std::fs::read(root.join("private"))?, b"private");
        if !writable {
            assert_eq!(Stamp::read(&std::fs::File::open(output.path())?)?, empty);
        }
    }
    tree.disarm_session_quantizer()?;
    let (mut file, stamp) = output.finish()?;
    assert_eq!((stamp.device, stamp.inode), (empty.device, empty.inode));
    assert_eq!(stamp.len, 16);
    let mut bytes = [0; 16];
    file.read_exact(&mut bytes)?;
    assert_eq!(&bytes, b"HEADpayload-data");
    drop(file);
    output.remove()?;
    tree.remove()?;
    std::fs::remove_dir_all(root)?;
    std::process::exit(73)
}
