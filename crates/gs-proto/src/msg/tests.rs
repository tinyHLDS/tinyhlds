use super::*;
use crate::delta::{Field, DT_ANGLE, DT_BYTE, DT_SHORT};

fn writer() -> MsgWriter {
    MsgWriter::new(256, false).expect("a size")
}

fn wrote(f: impl FnOnce(&mut MsgWriter) -> Done) -> Vec<u8> {
    let mut w = writer();
    f(&mut w).expect("written");
    w.bytes().to_vec()
}

fn reader(data: &[u8]) -> MsgReader {
    MsgReader::new(data.to_vec()).expect("a length")
}

#[test]
fn each_byte_writer_writes_the_engine_bytes() {
    assert_eq!(wrote(|w| w.byte(0x1ff)), [0xff]);
    assert_eq!(wrote(|w| w.short(-2)), [0xfe, 0xff]);
    assert_eq!(wrote(|w| w.long(0x0102_0304)), [4, 3, 2, 1]);
    assert_eq!(wrote(|w| w.float(1.0)), [0, 0, 0x80, 0x3f]);
    assert_eq!(wrote(|w| w.string(b"hi\0x")), b"hi\0");
    assert_eq!(wrote(|w| w.write(b"ab")), b"ab");
    assert_eq!(wrote(|w| w.angle(90.0)), [64]);
    assert_eq!(wrote(|w| w.angle(-90.0)), [192]);
    assert_eq!(wrote(|w| w.hires_angle(90.0)), [0, 0x40]);
    assert_eq!(wrote(|w| w.coord(-1.5)), [0xf4, 0xff]);
    assert_eq!(wrote(|w| w.space(3).map(|s| s[1] = 7)), [0, 7, 0]);
}

#[test]
fn print_joins_strings_and_clear_empties() {
    let mut w = writer();
    w.print(b"ab").expect("first");
    w.print(b"cd").expect("second");
    assert_eq!(w.bytes(), b"abcd\0");
    w.byte(1).expect("a byte");
    w.print(b"e").expect("after a byte");
    assert_eq!(w.bytes(), b"abcd\0\x01e\0");
    w.clear();
    assert_eq!(w.bytes(), b"");
}

#[test]
fn a_full_writer_is_an_error_or_overflows() {
    let mut w = MsgWriter::new(16, false).expect("a size");
    w.write(&[1; 16]).expect("it fits");
    assert!(matches!(w.byte(2), Err(MsgError::Engine(_))));
    assert_eq!(w.bytes(), [1; 16]);

    let mut w = MsgWriter::new(16, true).expect("a size");
    w.write(&[1; 16]).expect("it fits");
    w.short(2).expect("allowed");
    assert!(w.overflowed());
    assert_eq!(w.bytes(), [2, 0]);
    // SZ_Write stores nothing once overflowed.
    w.float(1.0).expect("allowed");
    assert_eq!(w.bytes().len(), 6);
    assert_eq!(&w.bytes()[2..], [1; 4]);
    w.clear();
    assert!(!w.overflowed());

    assert!(MsgWriter::new(15, true).is_err());
    assert!(MsgWriter::new(MAX_MESSAGE + 1, true).is_err());
    assert!(w.write(&[0; 17]).is_err());
    assert!(w.space(17).is_err());
    assert!(w.string(&[b'a'; 16]).is_err());
    assert!(w.print(&[b'a'; 16]).is_err());
}

#[test]
fn bit_writers_write_the_engine_bytes() {
    let run = |f: &dyn Fn(&mut MsgWriter) -> Done| {
        wrote(|w| {
            w.start_bits();
            f(w)?;
            w.end_bits()
        })
    };
    assert_eq!(run(&|_| Ok(())), [0]);
    assert_eq!(run(&|w| w.one_bit(1)), [1]);
    assert_eq!(run(&|w| w.bits(0x1ab, 9)), [0xab, 1]);
    // A value that does not fit becomes all ones.
    assert_eq!(run(&|w| w.bits(300, 4)), [0x0f]);
    assert_eq!(run(&|w| w.sbits(-3, 8)), [7]);
    assert_eq!(run(&|w| w.bit_string(b"a")), [b'a', 0]);
    assert_eq!(run(&|w| w.bit_data(&[9, 8])), [9, 8]);
    assert_eq!(run(&|w| w.bit_angle(90.0, 8)), [64]);
    // intval 1 -> flag, fraction flag 0, sign 0, then 12 bits of 1.
    assert_eq!(run(&|w| w.bit_coord(1.0)), [0b0000_1001, 0]);
    let vec = run(&|w| w.bit_vec3_coord([1.0, 0.0, 0.0]));
    assert_eq!(wrote(|w| w.vec3_coord([1.0, 0.0, 0.0])), vec);
    assert_eq!(vec, [0b0100_1001, 0, 0]);
}

#[test]
fn bit_calls_refuse_what_would_break_the_buffer() {
    let mut w = writer();
    assert_eq!(w.one_bit(1), Err(NOT_BIT_WRITING));
    assert_eq!(w.end_bits(), Err(NOT_BIT_WRITING));
    w.start_bits();
    assert!(w.is_bit_writing());
    for n in [0, 33, -1, i32::MAX] {
        assert_eq!(w.bits(1, n), Err(NUMBITS));
        assert_eq!(w.sbits(1, n), Err(NUMBITS));
    }
    assert!(matches!(w.bit_angle(1.0, 23), Err(MsgError::Engine(_))));
    w.end_bits().expect("the run is sound");
    assert!(!w.is_bit_writing());

    let mut r = reader(&[1]);
    assert!(r.one_bit().is_err());
    assert!(r.current_bit().is_err());
    assert!(r.end_bits().is_err());
    r.start_bits();
    assert!(r.bits(33).is_err());
    assert!(r.peek_bits(0).is_err());
    assert!(r.bit_data(MAX_MESSAGE + 1).is_err());
    assert!(MsgReader::new(vec![0; MAX_MESSAGE + 1]).is_err());
}

#[test]
fn each_byte_reader_reads_known_bytes() {
    let mut r = reader(&[
        200, 7, 0xfe, 0xff, 4, 3, 2, 1, 0, 0, 0x80, 0x3f, b'h', b'i', 0, b'a', b'\n', 64, 1, 0, 0,
        0x40, 0xf4, 0xff, 9, 8,
    ]);
    assert_eq!((r.byte(), r.char()), (200, 7));
    assert_eq!(r.short(), -2);
    assert_eq!(r.long(), 0x0102_0304);
    assert_eq!(r.float(), 1.0);
    assert_eq!(r.string(), b"hi");
    assert_eq!(r.string_line(), b"a");
    assert_eq!(r.angle(), 90.0);
    assert_eq!(r.hires_angle(), 90.0);
    assert_eq!(r.coord(), -1.5);
    assert_eq!(r.buf(2), Some(&[9, 8][..]));
    assert_eq!((r.read_count(), r.bad_read()), (26, false));
    r.begin();
    assert_eq!((r.read_count(), r.byte()), (0, 200));
}

#[test]
fn short_input_gives_the_engine_answers_and_marks_the_read_bad() {
    let short = |f: &dyn Fn(&mut MsgReader)| {
        let mut r = reader(&[5]);
        r.byte();
        assert!(!r.bad_read());
        f(&mut r);
        assert!(r.bad_read());
        assert_eq!(r.read_count(), 1);
    };
    short(&|r| assert_eq!(r.byte(), -1));
    short(&|r| assert_eq!(r.short(), -1));
    short(&|r| assert_eq!(r.long(), -1));
    short(&|r| assert_eq!(r.float(), -1.0));
    short(&|r| assert_eq!(r.buf(1), None));
    short(&|r| assert_eq!(r.string(), b""));
    short(&|r| assert_eq!(r.string_line(), b""));
    short(&|r| assert_eq!(r.angle(), 0.0));
    short(&|r| assert_eq!(r.hires_angle(), 0.0));
    short(&|r| assert_eq!(r.coord(), -0.125));
}

#[test]
fn bit_readers_read_what_was_written() {
    let mut w = writer();
    w.byte(42).expect("a byte");
    w.start_bits();
    w.one_bit(1).expect("one");
    w.bits(0x1ab, 9).expect("bits");
    w.sbits(-3, 8).expect("sbits");
    w.bit_string(b"yo").expect("string");
    w.bit_data(&[9, 8]).expect("data");
    w.bit_angle(90.0, 8).expect("angle");
    w.bit_coord(-5.0).expect("coord");
    w.bit_vec3_coord([3.0, 0.0, -7.0]).expect("vec");
    w.end_bits().expect("end");
    w.byte(43).expect("a byte");

    let mut r = reader(w.bytes());
    assert_eq!(r.byte(), 42);
    r.start_bits();
    assert!(r.is_bit_reading());
    assert_eq!(r.current_bit(), Ok(0));
    assert_eq!(r.one_bit(), Ok(1));
    assert_eq!(r.peek_bits(9), Ok(0x1ab));
    assert_eq!(r.bits(9), Ok(0x1ab));
    assert_eq!(r.current_bit(), Ok(10));
    assert_eq!(r.sbits(8), Ok(-3));
    assert_eq!(r.bit_string(), Ok(b"yo".to_vec()));
    assert_eq!(r.bit_data(2), Ok(vec![9, 8]));
    assert_eq!(r.bit_angle(8), Ok(90.0));
    assert_eq!(r.bit_coord(), Ok(-5.0));
    let mut v = [1.0, 2.0, 3.0];
    r.vec3_coord(&mut v).expect("vec");
    assert_eq!(v, [3.0, 2.0, -7.0]);
    r.end_bits().expect("end");
    assert_eq!(r.byte(), 43);
    assert!(!r.bad_read());
}

#[test]
fn a_bit_run_past_the_end_is_a_bad_read() {
    let mut r = reader(&[1]);
    r.start_bits();
    assert_eq!(r.bits(32), Ok(1));
    assert!(r.bad_read());
    assert_eq!(r.bit_string(), Ok(Vec::new()));
    r.end_bits().expect("end");
    assert!(r.bad_read());
    let mut r = reader(&[]);
    r.start_bits();
    assert_eq!(r.one_bit(), Ok(1));
    assert!(r.bad_read());
}

fn usercmd_table() -> Delta {
    let field = |name: &str, field_type, offset, significant_bits| Field {
        field_type,
        name: name.into(),
        offset,
        size: 1,
        significant_bits,
        premultiply: 1.0,
        postmultiply: 1.0,
    };
    // At the usercmd_t offsets.
    Delta::new(
        "usercmd_t".into(),
        "none".into(),
        vec![
            field("msec", DT_BYTE, 2, 8),
            field("viewangles[1]", DT_ANGLE, 8, 16),
            field("buttons", DT_SHORT, 30, 16),
        ],
    )
}

#[test]
fn a_usercmd_is_written_and_read_as_a_delta() {
    let d = usercmd_table();
    let mut from = [0; USERCMD_EXTENT];
    from[30] = 3;
    let mut to = from;
    to[2] = 10;
    to[8..12].copy_from_slice(&270.0f32.to_le_bytes());
    let mut w = writer();
    w.usercmd(&d, &to, &from).expect("written");
    let mut r = reader(w.bytes());
    let got = r.usercmd(&d, &from).expect("read");
    assert_eq!((got[2], got[30]), (10, 3));
    // COM_NormalizeAngles: 270 is -90.
    assert_eq!(f32::from_le_bytes(got[8..12].try_into().unwrap()), -90.0);
    assert_eq!((r.read_count(), r.bad_read()), (w.bytes().len(), false));

    let mut r = reader(&w.bytes()[..1]);
    r.usercmd(&d, &from).expect("short input is no error");
    assert!(r.bad_read());
}
