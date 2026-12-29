//! Compare a read-only sizing policy with one pre-created write-only file.
//! The executable is a disposable stream fixture, never an installed tool.

#[cfg(target_arch = "aarch64")]
#[test]
#[ignore = "local C++ compiler and isolated synthetic output stream"]
fn socket_policy_quantizer_output_command() -> Result<(), Box<dyn std::error::Error>> {
    use std::os::unix::process::CommandExt;
    let key = crate::supervision::DiagnosticKey::generate()?;
    let mut child = std::process::Command::new(rlq_vault::fsx::trusted_worker_path()?)
        .args([
            "--ignored",
            "--exact",
            "supervision::probe::quantizer::output_test::stream_worker",
        ])
        .env("RLQ_STREAM_TEST_PARENT", std::process::id().to_string())
        .stdin(std::process::Stdio::piped())
        .process_group(0)
        .spawn()?;
    let mut pipe = child.stdin.take().ok_or("missing watcher pipe")?;
    key.provision(&mut pipe)?;
    let status = child.wait()?;
    drop(pipe);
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
    let watcher = Watcher::arm(pid.to_str().ok_or("bad owner")?.parse()?)?;
    use rlq_vault::fsx::{QuantizerOutput, SessionTree};

    let source = br#"
#include <cerrno>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <fcntl.h>
#include <fstream>
#include <string>
#include <sys/stat.h>
#include <signal.h>
#include <sys/resource.h>
#include <unistd.h>

static bool denied(int result) {
    return result == -1 && (errno == EPERM || errno == EACCES);
}

static int writer(int argc, char **argv, struct rlimit bound) {
    if ((argc != 11 && argc != 12) || getenv("HOME") ||
        strcmp(argv[1], "--target-size") || strcmp(argv[2], "1048576") ||
        strcmp(argv[3], "--target-exclude") ||
        strcmp(argv[4], "IQ1_S,IQ1_M,IQ2_XXS,IQ2_XS,IQ2_S,IQ3_XXS,IQ3_S,IQ4_XS,IQ4_NL") ||
        strcmp(argv[5], "--imatrix") || (argc == 12 && strcmp(argv[7], "--allow-requantize")) ||
        strcmp(argv[argc-2], "F16") || strcmp(argv[argc-1], "1")) return 20;
    const char *model = argv[argc-4], *output = argv[argc-3];
    if (*model != '/' || *output != '/' || *argv[6] != '/') return 21;
    std::ifstream in(model, std::ios::binary), matrix(argv[6], std::ios::binary);
    const int mode = in.get();
    if (mode == EOF || matrix.get() != 'm' || (mode == 'q') != (argc == 12)) return 22;
    if (!denied(open(model, O_WRONLY)) || !denied(open(argv[6], O_WRONLY)) ||
        !denied(open(output, O_RDONLY))) return 23;
    std::ofstream out(output, std::ios::binary);
    if (!out.is_open()) return 24;
    // Make even an unexpected launch with a wrong cap observable to the parent.
    out.write("....", 4);
    out.flush();
    if (bound.rlim_cur != 1048576 || bound.rlim_max != 1048576) return 25;
    if (mode == 'c') {
        sleep(5);
        return 26;
    }
    out << std::string(524288, 'x');
    out.seekp(0);
    out.write("HEAD", 4);
    out.close();
    if (!out.good()) return 27;
    fprintf(stderr, "main: quantizing '%s' to '%s' as F16 using 1 threads\n", model, output);
    fputs("llama_model_quantize_impl: computing tensor quantization mix to achieve file size 1.00 MiB\n"
          "llama_model_quantize_impl: --target-exclude ignores quant types: iq1_s, iq1_m, iq2_xxs, iq2_xs, iq2_s, iq3_xxs, iq3_s, iq4_xs, iq4_nl\n"
          "[   1/   1] block.w - [32, 2], type = f16, converting to    q4_0 size = 2.00 MiB -> 0.50 MiB\n"
          "llama_model_quantize_impl: model size  =     2.00 MiB (16.0000 BPW)\n"
          "llama_model_quantize_impl: quant size  =     0.50 MiB ( 4.0000 BPW)\n", stderr);
    if (mode == 'm') fputs("unexpected trailing data\n", stderr);
    return 0;
}

int main(int argc, char **argv) {
    struct rlimit bound;
    if (getrlimit(RLIMIT_FSIZE, &bound)) return 11;
    if (argc != 6) return writer(argc, argv, bound);
    if (bound.rlim_cur != 4096 || bound.rlim_max != 4096) return 11;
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
    home.put_new("original model.gguf", &vec![b'o'; 2 << 20])?;
    for (name, mode) in [
        ("q8.gguf", b'q'),
        ("malformed.gguf", b'm'),
        ("cancel.gguf", b'c'),
    ] {
        home.put_new(name, &vec![mode; 2 << 20])?;
    }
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
    let executable =
        tree.arm_session_quantizer(&path, leaf, tree.data_stamp(leaf)?, &digest, || false)?;
    let program = path.join(leaf);
    let model = root.join("original model.gguf");
    let matrix = root.join("imatrix.gguf");
    let original = Stamp::read(&home.read("original model.gguf")?)?;
    let calibration = Stamp::read(&home.read("imatrix.gguf")?)?;
    const TARGET: u64 = 1 << 20;
    let request = QuantizerSizing {
        program: &program,
        executable,
        model: (&model, original),
        matrix: (&matrix, calibration),
        libraries: &[],
        target: TARGET,
        requantize: false,
    };
    let refused = |cap| -> Result<(), Box<dyn std::error::Error>> {
        let mut output = QuantizerOutput::new(&home, &root, cap)?;
        assert!(matches!(request.write_target(&output, || Ok(())),
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied));
        assert_eq!(output.path().metadata()?.len(), 0);
        output.remove()?;
        Ok(())
    };
    // The calling process must already have the exact irreversible cap.
    refused(TARGET)?;
    watcher.restrict_writer(TARGET)?;
    refused(TARGET - 1)?;
    refused(TARGET + 1)?;
    for name in [
        "original model.gguf",
        "q8.gguf",
        "malformed.gguf",
        "cancel.gguf",
    ] {
        let input = root.join(name);
        let stamp = Stamp::read(&home.read(name)?)?;
        let write = QuantizerSizing {
            model: (&input, stamp),
            requantize: name == "q8.gguf",
            ..request
        };
        let mut output = QuantizerOutput::new(&home, &root, TARGET)?;
        let result = write.write_target(&output, || {
            watcher.check_writer()?;
            if name == "cancel.gguf" && output.path().metadata()?.len() > 0 {
                return Err(io::ErrorKind::Interrupted.into());
            }
            Ok(())
        });
        match name {
            "cancel.gguf" => {
                assert!(matches!(result, Err(e) if e.kind() == io::ErrorKind::Interrupted));
                assert_eq!(output.path().metadata()?.len(), 4);
            }
            "malformed.gguf" => {
                assert!(matches!(result, Err(e) if e.kind() == io::ErrorKind::InvalidData));
                assert_eq!(output.path().metadata()?.len(), 524_292);
            }
            _ => {
                assert_eq!(result?, (519_046, 529_530));
                let (mut file, stamp) = output.finish()?;
                assert_eq!(stamp.len, 524_292);
                let mut data = Vec::new();
                file.read_to_end(&mut data)?;
                assert_eq!(data.len(), 524_292);
                assert!(
                    data.strip_prefix(b"HEAD")
                        .is_some_and(|body| body.iter().all(|b| *b == b'x'))
                );
            }
        }
        assert_eq!(Stamp::read(&home.read(name)?)?, stamp);
        output.remove()?;
    }

    // Lower the cap for the original raw-policy and kernel-denial controls.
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
