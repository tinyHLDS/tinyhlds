//! Runs the recorded cases of `testdata/recorded` and compares every byte and every return value.

use std::collections::BTreeMap;

use gs_proto::bits::{BitReader, BitWriter, SizeBuf, SIZEBUF_ALLOW_OVERFLOW};
use gs_proto::{crc, info, md5, munge, strtools};
use serde_json::Value;

const COUNT: usize = 500;

/// The recorded vectors of `module`, grouped by function.
fn vectors(module: &str) -> BTreeMap<String, Vec<Value>> {
    let text = recorded::recorded(module);
    let mut groups: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for line in text.lines() {
        let v: Value = serde_json::from_str(line).expect("json line");
        let name = v["fn"].as_str().expect("fn").to_string();
        groups.entry(name).or_default().push(v);
    }
    for (name, list) in &groups {
        assert_eq!(list.len(), COUNT, "{name}: wrong vector count");
    }
    groups
}

fn unhex(s: &str) -> Vec<u8> {
    assert!(s.len().is_multiple_of(2), "odd hex length");
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("hex"))
        .collect()
}

fn int(v: &Value, key: &str) -> i64 {
    v[key]
        .as_i64()
        .unwrap_or_else(|| panic!("missing int {key}"))
}

fn hexs(v: &Value, key: &str) -> Vec<u8> {
    unhex(
        v[key]
            .as_str()
            .unwrap_or_else(|| panic!("missing hex {key}")),
    )
}

/// `res` holds C integers; signed results (SBits) are printed negative, so
/// normalise everything to the 32-bit pattern the Rust side produces.
fn u32_list(v: &Value) -> Vec<u64> {
    v["res"]
        .as_array()
        .expect("res")
        .iter()
        .map(|x| u64::from(x.as_i64().expect("i64") as u32))
        .collect()
}

fn args_bytes(v: &Value, key: &str) -> Vec<u8> {
    v["args"][key]
        .as_array()
        .unwrap_or_else(|| panic!("missing array {key}"))
        .iter()
        .map(|x| x.as_u64().expect("byte") as u8)
        .collect()
}

fn f32_bits(v: &Value, key: &str) -> f32 {
    f32::from_bits(int(&v["args"], key) as u32)
}

fn check_writer(fname: &str, list: &[Value]) {
    for v in list {
        let maxsize = int(v, "maxsize") as usize;
        let start = int(v, "start") as usize;
        let init = hexs(v, "init");
        let mut sb = SizeBuf::new(init, maxsize, start.min(maxsize), SIZEBUF_ALLOW_OVERFLOW);

        let pre_n = int(v, "pre_n") as u32;
        let pre_v = v["pre_v"].as_u64().expect("pre_v");
        let mut w = BitWriter::start(&mut sb);
        for k in 0..pre_n {
            w.write_one_bit(((pre_v >> k) & 1) as i32);
        }
        let a = &v["args"];
        match fname {
            "MSG_WriteBits" => w.write_bits(int(a, "data") as u32, int(a, "numbits") as i32),
            "MSG_WriteOneBit" => w.write_one_bit(int(a, "value") as i32),
            "MSG_WriteSBits" => w.write_sbits(int(a, "data") as i32, int(a, "numbits") as i32),
            "MSG_WriteBitString" => w.write_bit_string(&args_bytes(v, "s")),
            "MSG_WriteBitData" => w.write_bit_data(&args_bytes(v, "d")),
            "MSG_WriteBitAngle" => w.write_bit_angle(f32_bits(v, "f"), int(a, "numbits") as i32),
            "MSG_WriteBitCoord" => w.write_bit_coord(f32_bits(v, "f")),
            "MSG_WriteBitVec3Coord" => {
                let f = a["f"].as_array().expect("f");
                let fa = [0, 1, 2].map(|k| f32::from_bits(f[k].as_u64().expect("bits") as u32));
                w.write_bit_vec3(fa);
            }
            other => panic!("unknown writer {other}"),
        }
        w.end();

        let ctx = format!("{fname} i={}", int(v, "i"));
        assert_eq!(sb.flags() as i64, int(v, "flags"), "{ctx}: flags");
        assert_eq!(sb.cursize() as i64, int(v, "cursize"), "{ctx}: cursize");
        assert_eq!(sb.bytes(), hexs(v, "out").as_slice(), "{ctx}: bytes");
    }
}

fn check_reader(fname: &str, list: &[Value]) {
    for v in list {
        let maxsize = int(v, "maxsize") as usize;
        let cursize = int(v, "cursize") as usize;
        let start = int(v, "start") as usize;
        let sb = SizeBuf::new(hexs(v, "buf"), maxsize, cursize, SIZEBUF_ALLOW_OVERFLOW);

        let mut r = BitReader::start(&sb, start);
        for _ in 0..int(v, "pre_n") {
            r.read_one_bit();
        }
        let a = &v["args"];
        let res: Vec<u64> = match fname {
            "MSG_ReadBits" => vec![u64::from(r.read_bits(int(a, "numbits") as i32))],
            "MSG_ReadOneBit" => vec![r.read_one_bit() as u32 as u64],
            "MSG_ReadSBits" => vec![r.read_sbits(int(a, "numbits") as i32) as u32 as u64],
            "MSG_ReadBitData" => r
                .read_bit_data(int(a, "length") as usize)
                .into_iter()
                .map(u64::from)
                .collect(),
            "MSG_ReadBitAngle" => {
                vec![u64::from(
                    r.read_bit_angle(int(a, "numbits") as i32).to_bits(),
                )]
            }
            "MSG_ReadBitCoord" => vec![u64::from(r.read_bit_coord().to_bits())],
            "MSG_ReadBitVec3Coord" => {
                let mut fa = [0f32; 3];
                r.read_bit_vec3(&mut fa);
                fa.iter().map(|f| u64::from(f.to_bits())).collect()
            }
            "MSG_PeekBits" => vec![u64::from(r.peek_bits(int(a, "numbits") as i32))],
            "MSG_ReadBitString" => r.read_bit_string().into_iter().map(u64::from).collect(),
            other => panic!("unknown reader {other}"),
        };
        let end = r.end();

        let ctx = format!("{fname} i={}", int(v, "i"));
        assert_eq!(res, u32_list(v), "{ctx}: result");
        assert_eq!(
            end.readcount as i64,
            int(v, "readcount"),
            "{ctx}: readcount"
        );
        assert_eq!(i64::from(end.badread), int(v, "badread"), "{ctx}: badread");
    }
}

#[test]
fn bits_writers_match_original_bytes() {
    for (name, list) in vectors("bits")
        .iter()
        .filter(|(n, _)| n.starts_with("MSG_Write"))
    {
        check_writer(name, list);
    }
}

#[test]
fn bits_readers_match_original_results() {
    for (name, list) in vectors("bits")
        .iter()
        .filter(|(n, _)| !n.starts_with("MSG_Write"))
    {
        check_reader(name, list);
    }
}

#[test]
fn munge_matches_original_bytes() {
    for (name, list) in vectors("munge") {
        for v in &list {
            let mut data = hexs(v, "in");
            assert_eq!(data.len() as i64, int(v, "len"));
            let seq = int(v, "seq") as i32;
            match name.as_str() {
                "COM_Munge" => munge::com_munge(&mut data, seq),
                "COM_UnMunge" => munge::com_unmunge(&mut data, seq),
                "COM_Munge2" => munge::com_munge2(&mut data, seq),
                "COM_UnMunge2" => munge::com_unmunge2(&mut data, seq),
                "COM_Munge3" => munge::com_munge3(&mut data, seq),
                "COM_UnMunge3" => munge::com_unmunge3(&mut data, seq),
                other => panic!("unknown munge {other}"),
            }
            assert_eq!(data, hexs(v, "out"), "{name} i={}", int(v, "i"));
        }
    }
}

#[test]
fn crc_matches_the_original() {
    for (name, list) in vectors("crc") {
        for v in &list {
            let data = hexs(v, "in");
            let got = match name.as_str() {
                "CRC32_ProcessBuffer" => {
                    format!(
                        "{:08x}",
                        crc::crc32_final(crc::crc32_process_buffer(crc::crc32_init(), &data))
                    )
                }
                "COM_BlockSequenceCRCByte" => {
                    let len = int(v, "len") as usize;
                    assert_eq!(len, data.len());
                    let seq = int(v, "seq") as i32;
                    format!("{:02x}", crc::com_block_sequence_crc_byte(&data, len, seq))
                }
                other => panic!("unknown crc {other}"),
            };
            assert_eq!(got, v["out"].as_str().unwrap(), "{name} i={}", int(v, "i"));
        }
    }
}

#[test]
fn md5_matches_the_original() {
    for (_, list) in vectors("md5") {
        for v in &list {
            let data = hexs(v, "in");
            let mut ctx = md5::Md5Context::new();
            let mut off = 0usize;
            for c in v["chunks"].as_array().expect("chunks") {
                let n = c.as_u64().expect("chunk") as usize;
                ctx.update(&data[off..off + n]);
                off += n;
            }
            assert_eq!(off, data.len());
            let digest = ctx.finalize();
            assert_eq!(digest.to_vec(), hexs(v, "out"), "MD5 i={}", int(v, "i"));
        }
    }
}

/// The info strings, against recorded results of the engine.
#[test]
fn info_strings_and_text_readers_match_the_engine() {
    for (name, list) in vectors("info") {
        for v in &list {
            let mut s = hexs(v, "s");
            let text = String::from_utf8_lossy(&s).into_owned();
            let i = int(v, "i");
            let ok = |got: bool| assert_eq!(i64::from(got), int(v, "ok"), "{name} i={i}");
            match name.as_str() {
                "Info_SetValueForStarKey" => {
                    let (key, value) = (hexs(v, "key"), hexs(v, "value"));
                    let maxsize = int(v, "maxsize") as usize;
                    ok(info::info_set_value_for_star_key(&mut s, &key, &value, maxsize).is_ok());
                }
                "Info_ValueForKey" => s = info::info_value_for_key(&s, &hexs(v, "key")).to_vec(),
                "Info_RemoveKey" => info::info_remove_key(&mut s, &hexs(v, "key")),
                "Info_IsValid" => {
                    ok(info::info_is_valid(&s));
                    continue;
                }
                "Q_atoi" => {
                    let got = i64::from(strtools::atoi(&s));
                    assert_eq!(got, int(v, "value"), "{name} {text:?}");
                    continue;
                }
                "Q_atof" => {
                    let got = strtools::atof_f64(&s);
                    let bits = u64::from_str_radix(v["bits"].as_str().expect("bits"), 16);
                    let want = f64::from_bits(bits.expect("hex"));
                    let same = got.to_bits() == want.to_bits() || got.is_nan() && want.is_nan();
                    assert!(same, "{name} {text:?}: {got:e}, the C library {want:e}");
                    continue;
                }
                "COM_Parse" => {
                    let (mut pos, mut quotes, mut token) = (0, false, Vec::new());
                    let ends = v["ends"].as_array().expect("ends");
                    let tokens = v["tokens"].as_array().expect("tokens");
                    for (end, want) in ends.iter().zip(tokens) {
                        pos = strtools::com_parse(&s, pos, &mut quotes, &mut token)
                            .unwrap_or_else(|| panic!("{name} {text:?}: ends at {pos}"));
                        let want = unhex(want.as_str().expect("token"));
                        assert!(token == want, "{name} {text:?}: {}", token.len());
                        assert_eq!(pos as u64, end.as_u64().expect("end"), "{text:?}");
                    }
                    if ends.len() < 20 {
                        let more = strtools::com_parse(&s, pos, &mut quotes, &mut token);
                        assert_eq!(more, None, "{name} {text:?}");
                    }
                    continue;
                }
                "COM_ParseLine" => {
                    let lines: Vec<&[u8]> = strtools::com_lines(&s).collect();
                    let want = v["lines"].as_array().expect("lines").iter();
                    let want: Vec<_> = want.map(|l| unhex(l.as_str().expect("line"))).collect();
                    assert!(lines == want, "{name} {text:?}");
                    continue;
                }
                "Info_CollectFields" => {
                    s = info::TransmittedFields::new(&hexs(v, "fields"))
                        .0
                        .collect(&s);
                }
                _ => panic!("no port of {name}"),
            }
            assert_eq!(s, hexs(v, "out"), "{name} i={i}");
        }
    }
}
