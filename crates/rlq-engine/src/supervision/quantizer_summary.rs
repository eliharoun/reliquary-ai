//! Only pinned sizing and writer transcripts can supply rounded tensor payload
//! bounds. These numbers exclude GGUF headers and alignment padding.
use std::io::{ErrorKind::InvalidData, Result};

const MIB: u64 = 1 << 20;
const MAX_EXACT: u64 = 1 << 53;
const DRY: &str = "main: calculating quantization size for '";
const TARGET: &str =
    "llama_model_quantize_impl: computing tensor quantization mix to achieve file size ";
const EXCLUDE: &str = "llama_model_quantize_impl: --target-exclude ignores quant types: ";
const MODEL: &str = "llama_model_quantize_impl: model size  = ";
const QUANT: &str = "llama_model_quantize_impl: quant size  = ";

// Fixed-point C-locale %f, including minimum field width and decimal count.
fn fixed(field: &str, width: usize, digits: usize) -> Option<u64> {
    let number = field.trim_start_matches(' ');
    let (whole, fraction) = number.split_once('.')?;
    if field.len() != width.max(number.len())
        || whole.is_empty()
        || (whole.len() > 1 && whole.starts_with('0'))
        || fraction.len() != digits
    {
        return None;
    }
    whole
        .bytes()
        .chain(fraction.bytes())
        .try_fold(0u64, |n, b| {
            b.is_ascii_digit().then_some(())?;
            n.checked_mul(10)?.checked_add(u64::from(b - b'0'))
        })
}

// Up to 2^53 bytes the tool's double division by 2^20 is exact. Its %.2f
// rounds to the nearest hundredth with even ties. For reported totals keep
// both endpoints inclusive even when the tie would round away.
fn requested(bytes: u64) -> u64 {
    let scaled = bytes * 100;
    let (q, r) = (scaled / MIB, scaled % MIB);
    q + u64::from(r > MIB / 2 || (r == MIB / 2 && q % 2 == 1))
}

fn total(line: &str) -> Option<(u64, u64, u64)> {
    let (size, bpw) = line.strip_suffix(" BPW)")?.split_once(" MiB (")?;
    let n = fixed(size, 8, 2)?;
    let rate = fixed(bpw, 7, 4)?;
    if n == 0 || n > requested(MAX_EXACT) || !(1..=640_000).contains(&rate) {
        return None;
    }
    let low = ((2 * n - 1) * MIB).div_ceil(200);
    let high = (2 * n + 1) * MIB / 200;
    (high <= MAX_EXACT).then_some((low, high, rate))
}

fn banner(rest: &str) -> bool {
    rest.strip_suffix("' as F16 using 1 threads")
        .is_some_and(|path| !path.is_empty() && !path.chars().any(char::is_control))
}

fn exclusions(list: &str) -> bool {
    // The tool prints the names in ggml_type order, not argument order.
    let mut remaining = [
        "IQ1_S", "IQ1_M", "IQ2_XXS", "IQ2_XS", "IQ2_S", "IQ3_XXS", "IQ3_S", "IQ4_XS", "IQ4_NL",
    ];
    for name in list.split(", ") {
        let Some(entry) = remaining
            .iter_mut()
            .find(|s| !s.is_empty() && s.eq_ignore_ascii_case(name))
        else {
            return false;
        };
        *entry = "";
    }
    remaining.iter().all(|s| s.is_empty())
}

fn diagnostic(line: &str, writer: bool) -> bool {
    let lower = line.to_ascii_lowercase();
    // Timing goes to stdout, never stderr. The dry-run conversion line
    // annotates the final size with a type. A writer instead prints
    // "converting to" before the sizes and ends at the MiB unit.
    if writer
        && (lower.contains("main:")
            || lower.contains("quantize time")
            || lower.contains("total time")
            || lower.contains("dry run")
            || lower.contains("dry-run")
            || lower.contains("did not find imatrix")
            || lower.contains("different from tensor size")
            || (lower.contains("mib ->")
                && (!lower.contains("converting to ") || !line.ends_with(" MiB"))))
    {
        return false;
    }
    if lower.contains("llama_model_quantize_impl:")
        && !line.starts_with("llama_model_quantize_impl: have importance matrix data with ")
    {
        return false;
    }
    if [
        "clamp",
        "fallback",
        "falling back",
        "warn",
        "failed",
        "fatal",
        "interrupted",
        "not reachable",
        "below the",
        "safety limit",
        "skipping",
        "no imatrix data",
        "mismatch",
        "invalid",
        "calculating quantization size",
        "main: quantizing",
        "computing tensor quantization mix",
        "--target-exclude",
        "model size",
        "quant size",
    ]
    .iter()
    .any(|word| lower.contains(word))
    {
        return false;
    }
    if !lower.contains("error") {
        return true;
    }
    // The optimizer prints a numeric error metric for each tensor.
    let Some((name, value)) = line.split_once(" bpw,\terror: ") else {
        return false;
    };
    name.starts_with("\ttarget_bpw_type: ")
        && !name.to_ascii_lowercase().contains("error")
        && fixed(value.strip_suffix(" (pinned)").unwrap_or(value), 0, 4).is_some()
}

pub(super) fn parse(stderr: &[u8], target_bytes: u64) -> Result<(u64, u64)> {
    transcript(stderr, target_bytes, None)
}

/// A successful writer summary supplies payload bounds only. The caller
/// must independently verify the resulting file and enforce its size cap.
pub(super) fn parse_writer(
    stderr: &[u8],
    target_bytes: u64,
    model: &str,
    output: &str,
) -> Result<(u64, u64)> {
    if model == output
        || [model, output]
            .iter()
            .any(|s| s.is_empty() || s.len() > 16 << 10 || s.chars().any(char::is_control))
    {
        return Err(InvalidData.into());
    }
    let expected = format!("main: quantizing '{model}' to '{output}' as F16 using 1 threads");
    transcript(stderr, target_bytes, Some(&expected))
}

fn transcript(stderr: &[u8], target_bytes: u64, writer: Option<&str>) -> Result<(u64, u64)> {
    if !(1..=MAX_EXACT).contains(&target_bytes)
        || stderr.len() > 16 << 20
        || !stderr.ends_with(b"\n")
    {
        return Err(InvalidData.into());
    }
    let text = std::str::from_utf8(stderr).map_err(|_| InvalidData)?;
    let mut started = false;
    let mut target = false;
    let mut excluded = false;
    let mut original = None;
    let mut result = None;
    for line in text.split_terminator('\n') {
        if line.len() > 16 << 10 || line.chars().any(|c| c.is_control() && c != '\t') {
            return Err(InvalidData.into());
        }
        if line.is_empty() {
            continue;
        }
        if result.is_some() {
            return Err(InvalidData.into());
        }
        if let Some((model_min, _, model_rate)) = original {
            let (low, high, rate) =
                total(line.strip_prefix(QUANT).ok_or(InvalidData)?).ok_or(InvalidData)?;
            if high >= model_min || high > target_bytes || rate >= model_rate {
                return Err(InvalidData.into());
            }
            result = Some((low, high));
        } else if writer == Some(line) || line.starts_with(DRY) {
            let valid = match writer {
                Some(expected) => line == expected,
                None => line.strip_prefix(DRY).is_some_and(banner),
            };
            if started || !valid {
                return Err(InvalidData.into());
            }
            started = true;
        } else if let Some(rest) = line.strip_prefix(TARGET) {
            let size = rest.strip_suffix(" MiB").ok_or(InvalidData)?;
            if !started || target || fixed(size, 0, 2) != Some(requested(target_bytes)) {
                return Err(InvalidData.into());
            }
            target = true;
        } else if let Some(rest) = line.strip_prefix(EXCLUDE) {
            if !target || excluded || !exclusions(rest) {
                return Err(InvalidData.into());
            }
            excluded = true;
        } else if let Some(rest) = line.strip_prefix(MODEL) {
            if !excluded {
                return Err(InvalidData.into());
            }
            original = Some(total(rest).ok_or(InvalidData)?);
        } else if !diagnostic(line, writer.is_some()) {
            return Err(InvalidData.into());
        }
    }
    result.ok_or_else(|| InvalidData.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    const INPUT: &str = concat!(
        "main: calculating quantization size for 'model.gguf' as F16 using 1 threads\n",
        "llama_model_quantize_impl: computing tensor quantization mix to achieve file size 1.00 MiB\n",
        "llama_model_quantize_impl: --target-exclude ignores quant types: iq1_s, iq1_m, iq2_xxs, iq2_xs, iq2_s, iq3_xxs, iq3_s, iq4_xs, iq4_nl\n",
        "\ttarget_bpw_type: block.w -\t    q4_0, \t4.5000 bpw,\terror: 0.1250 (pinned)\n",
        "[   1/   1] block.w - [32, 2], type = f16, size = 2.00 MiB -> 0.50 MiB (q4_0)\n",
        "llama_model_quantize_impl: model size  =     2.00 MiB (16.0000 BPW)\n",
        "llama_model_quantize_impl: quant size  =     0.50 MiB ( 4.0000 BPW)\n",
    );

    #[test]
    fn writer_requires_one_exact_banner_and_complete_summary() -> Result<()> {
        let model = "/owner's folder/weights.gguf";
        let output = "/session/model.gguf";
        let writer = INPUT
            .replace(
                "calculating quantization size for 'model.gguf'",
                &format!("quantizing '{model}' to '{output}'"),
            )
            .replace(
                "size = 2.00 MiB -> 0.50 MiB (q4_0)",
                "converting to    q4_0 size = 2.00 MiB -> 0.50 MiB",
            );
        let check = |text: &str| parse_writer(text.as_bytes(), MIB, model, output);
        assert_eq!(check(&writer)?, (519_046, 529_530));
        assert!(parse(writer.as_bytes(), MIB).is_err());
        assert!(check(INPUT).is_err());
        assert!(parse_writer(writer.as_bytes(), MIB * 2, model, output).is_err());
        assert!(parse_writer(writer.as_bytes(), MIB, output, model).is_err());
        for line in writer.lines().filter(|line| {
            line.starts_with("main:") || line.starts_with("llama_model_quantize_impl:")
        }) {
            let entry = format!("{line}\n");
            for bad in [String::new(), entry.repeat(2), format!("prefix {entry}")] {
                assert!(check(&writer.replace(&entry, &bad)).is_err());
            }
        }
        for (from, to) in [
            (model, "/other.gguf"),
            (output, "/other/model.gguf"),
            ("F16", "Q4_0"),
            ("1 threads", "2 threads"),
            ("iq4_nl", "iq4_xs"),
            ("0.50 MiB", "1.01 MiB"),
            (
                "converting to    q4_0 size = 2.00 MiB -> 0.50 MiB",
                "size = 2.00 MiB -> 0.50 MiB (q4_0)",
            ),
        ] {
            assert!(check(&writer.replace(from, to)).is_err());
        }
        for bad in [
            "main: calculating quantization size for 'model.gguf' as F16 using 1 threads",
            "main: quantizing 'other' to 'else' as F16 using 1 threads",
            "main: quantize time =    10.00 ms",
            "main:    total time =    11.00 ms",
            "WARNING: fallback quantization",
            "clamping to maximum",
            "target not reachable",
            "failed to save progress",
            "interrupted",
            "====== llama_model_quantize_impl: did not find imatrix data for block.w",
        ] {
            assert!(check(&format!("{bad}\n{writer}")).is_err());
            assert!(check(&format!("{writer}{bad}\n")).is_err());
        }
        for bad in ["", output, "/folder\t/name"] {
            let changed = writer.replace(model, bad);
            assert!(parse_writer(changed.as_bytes(), MIB, bad, output).is_err());
        }
        Ok(())
    }

    #[test]
    fn exact_exclusions_follow_target() -> Result<()> {
        let reordered = INPUT.replace("iq1_s, iq1_m", "IQ1_M, iQ1_S");
        assert_eq!(parse(reordered.as_bytes(), MIB)?, (519_046, 529_530));
        for invalid in [
            "",
            ", iq4_nl, IQ4_NL",
            ", IQ1_S, iq4_nl",
            ", IQ1_S",
            ", iq4_xs",
            ", q4_0",
            ",iq4_nl",
            ", iq4_nl, ",
        ] {
            assert!(parse(INPUT.replace(", iq4_nl", invalid).as_bytes(), MIB).is_err());
        }
        let record = INPUT
            .lines()
            .find(|s| s.starts_with(EXCLUDE))
            .ok_or(InvalidData)?;
        let moved = INPUT
            .replace(&format!("{record}\n"), "")
            .replace(TARGET, &format!("{record}\n{TARGET}"));
        assert!(parse(moved.as_bytes(), MIB).is_err());
        Ok(())
    }

    #[test]
    fn path_can_include_apostrophes_but_no_controls() -> Result<()> {
        let quoted = INPUT.replace("model.gguf", "/owner's files/model.gguf");
        assert_eq!(parse(quoted.as_bytes(), MIB)?, (519_046, 529_530));
        assert!(parse(INPUT.replace("model.gguf", "a\tb").as_bytes(), MIB).is_err());
        Ok(())
    }

    #[test]
    fn rounded_payload_only() -> Result<()> {
        assert_eq!(parse(INPUT.as_bytes(), MIB)?, (519_046, 529_530));
        assert_eq!(requested(MIB / 8), 12);
        assert_eq!(requested(3 * MIB / 8), 38);
        let ties = INPUT
            .replace("0.50 MiB", "0.12 MiB")
            .replace("4.0000 BPW", "0.9600 BPW");
        assert_eq!(parse(ties.as_bytes(), MIB)?.1, MIB / 8);
        assert!(parse(INPUT.as_bytes(), MIB - 5243).is_err());
        assert!(parse(INPUT.as_bytes(), u64::MAX).is_err());
        assert!(parse(INPUT.as_bytes(), 0).is_err());
        Ok(())
    }

    #[test]
    fn malformed_or_ambiguous_output_is_not_a_measurement() {
        for line in INPUT
            .lines()
            .filter(|s| s.starts_with("main:") || s.starts_with("llama_model_quantize_impl:"))
        {
            let record = format!("{line}\n");
            for replacement in [String::new(), record.repeat(2), format!("prefix {record}")] {
                assert!(parse(INPUT.replace(&record, &replacement).as_bytes(), MIB).is_err());
            }
        }
        for (from, to) in [
            ("0.50 MiB", "1.00 MiB"),
            ("2.00 MiB", "0.50 MiB"),
            ("2.00 MiB", "0.48 MiB"),
            ("4.0000 BPW", "16.0000 BPW"),
            ("0.50 MiB", "0.00 MiB"),
            ("0.50 MiB", "0.5 MiB"),
            ("0.50 MiB", "0,50 MiB"),
            ("0.50 MiB", "0.50 GiB"),
            ("0.50 MiB", "-.50 MiB"),
            ("0.50 MiB", "18446744073709551615.99 MiB"),
            ("0.50 MiB", " NaN MiB"),
            ("1.00 MiB", "01.00 MiB"),
            ("1.00 MiB", "1.0e0 MiB"),
            ("4.0000 BPW", "NaN BPW"),
            ("error: 0.1250", "error: nan"),
            ("F16 using", "COPY using"),
            ("1 threads", "2 threads"),
        ] {
            assert!(
                parse(INPUT.replace(from, to).as_bytes(), MIB).is_err(),
                "{to}"
            );
        }
        for bad in [
            "clamping to minimum",
            "clamping to maximum",
            "WARNING: fallback quantization",
            "-> falling back to F16",
            "main: error: input",
            "failed to quantize",
            "interrupted",
            "\x1b[31m",
            "bad\0line",
            "a\rb",
        ] {
            assert!(parse(format!("{bad}\n{INPUT}").as_bytes(), MIB).is_err());
        }
        assert!(parse(INPUT.trim_end().as_bytes(), MIB).is_err());
        assert!(parse(format!("{INPUT}trailing\n").as_bytes(), MIB).is_err());
        assert!(parse(format!("{}\n{INPUT}", "x".repeat(16385)).as_bytes(), MIB).is_err());
        assert!(parse(&[0xff, b'\n'], MIB).is_err());
        assert!(parse(&vec![b'\n'; (16 << 20) + 1], MIB).is_err());
    }
}
