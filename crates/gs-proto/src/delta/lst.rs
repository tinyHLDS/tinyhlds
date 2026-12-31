//! Reads one table of delta.lst, as DELTA_ParseDescription does, with the words of COM_Parse. A
//! token pushed back is returned again by the next call.

use crate::strtools::{atof, atoi, com_parse};

use super::layout::{self, LayoutTable};
use super::{
    Delta, Field, DT_ANGLE, DT_BYTE, DT_FLOAT, DT_INTEGER, DT_SHORT, DT_SIGNED, DT_STRING,
    DT_TIMEWINDOW_8, DT_TIMEWINDOW_BIG,
};

/// Error from reading delta.lst. The messages follow the engine's Sys_Error
/// texts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LstError {
    pub message: String,
}

fn fail<T>(message: impl Into<String>) -> Result<T, LstError> {
    Err(LstError {
        message: message.into(),
    })
}

/// COM_Parse with the unget flag. `token` holds the last token read.
struct Tokens<'a> {
    s: &'a [u8],
    pos: usize,
    quotes: bool,
    token: Vec<u8>,
    unget: bool,
}

impl<'a> Tokens<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            // lossy: delta.lst has ASCII names
            s: text.as_bytes(),
            pos: 0,
            quotes: false,
            token: Vec::new(),
            unget: false,
        }
    }

    /// The next `parse` leaves the token as it is.
    fn unget(&mut self) {
        self.unget = true;
    }

    /// COM_Parse. At the end of the text the token is empty.
    fn parse(&mut self) {
        if self.unget {
            self.unget = false;
            return;
        }
        let next = com_parse(self.s, self.pos, &mut self.quotes, &mut self.token);
        self.pos = next.unwrap_or(self.s.len());
    }

    fn is(&self, word: &str) -> bool {
        // lossy: a keyword
        self.token.eq_ignore_ascii_case(word.as_bytes())
    }

    fn empty(&self) -> bool {
        self.token.is_empty()
    }

    fn token_str(&self) -> String {
        crate::text::decode(&self.token).into_owned()
    }
}

/// The `|`-separated type names up to `,`.
fn parse_type(tk: &mut Tokens<'_>) -> Result<u32, LstError> {
    let mut ty = 0u32;
    loop {
        tk.parse();
        if tk.empty() {
            return fail("DELTA_ParseType:  Expecting fieldtype info\n");
        }
        if tk.is(",") {
            return Ok(ty);
        }
        if tk.is("|") {
            continue;
        }
        ty |= if tk.is("DT_SIGNED") {
            DT_SIGNED
        } else if tk.is("DT_BYTE") {
            DT_BYTE
        } else if tk.is("DT_SHORT") {
            DT_SHORT
        } else if tk.is("DT_FLOAT") {
            DT_FLOAT
        } else if tk.is("DT_INTEGER") {
            DT_INTEGER
        } else if tk.is("DT_ANGLE") {
            DT_ANGLE
        } else if tk.is("DT_TIMEWINDOW_8") {
            DT_TIMEWINDOW_8
        } else if tk.is("DT_TIMEWINDOW_BIG") {
            DT_TIMEWINDOW_BIG
        } else if tk.is("DT_STRING") {
            DT_STRING
        } else {
            return fail(format!(
                "DELTA_ParseType:  Unknown type or type flag {}\n",
                tk.token_str()
            ));
        };
    }
}

/// The offset of a field in the table's struct.
fn find_offset(table: &LayoutTable, name: &[u8]) -> Result<usize, LstError> {
    table
        .fields
        .iter()
        // lossy: a field name of the program
        .find(|(f, _)| f.as_bytes().eq_ignore_ascii_case(name))
        .map(|&(_, off)| off)
        .ok_or_else(|| LstError {
            message: format!(
                "DELTA_FindOffset: Couldn't find offset for {}!!!\n",
                crate::text::decode(name)
            ),
        })
}

/// The token is DEFINE_DELTA or DEFINE_DELTA_POST.
fn parse_field(tk: &mut Tokens<'_>, table: &LayoutTable) -> Result<Field, LstError> {
    let readpost = if tk.is("DEFINE_DELTA") {
        false
    } else if tk.is("DEFINE_DELTA_POST") {
        true
    } else {
        return fail(format!(
            "DELTA_ParseField:  Expecting DEFINE_*, got {}\n",
            tk.token_str()
        ));
    };
    tk.parse();
    if !tk.is("(") {
        return fail(format!(
            "DELTA_ParseField:  Expecting (, got {}\n",
            tk.token_str()
        ));
    }
    tk.parse();
    if tk.empty() {
        return fail("DELTA_ParseField:  Expecting fieldname\n");
    }
    let raw_name = tk.token.clone();
    let offset = find_offset(table, &raw_name)?;
    let name_len = raw_name.len().min(31);
    let name = crate::text::decode(&raw_name[..name_len]).into_owned();

    tk.parse();
    let field_type = parse_type(tk)?;

    tk.parse();
    let significant_bits = atoi(&tk.token);
    tk.parse();
    tk.parse();
    let premultiply = atof(&tk.token);
    let postmultiply = if readpost {
        tk.parse();
        tk.parse();
        atof(&tk.token)
    } else {
        1.0
    };

    tk.parse();
    if !tk.is(")") {
        return fail(format!(
            "DELTA_ParseField:  Expecting ), got {}\n",
            tk.token_str()
        ));
    }
    tk.parse();
    if !tk.is(",") {
        tk.unget();
    }
    Ok(Field {
        field_type,
        name,
        offset,
        size: 1,
        significant_bits,
        premultiply,
        postmultiply,
    })
}

/// Fields until the closing `}`.
fn parse_fields(
    tk: &mut Tokens<'_>,
    table: &LayoutTable,
    out: &mut Vec<Field>,
) -> Result<(), LstError> {
    loop {
        if tk.is("}") {
            tk.unget();
            return Ok(());
        }
        tk.parse();
        if tk.empty() {
            return Ok(());
        }
        out.push(parse_field(tk, table)?);
    }
}

/// Skips a table block whose name does not match.
fn skip_description(tk: &mut Tokens<'_>) -> Result<(), LstError> {
    tk.parse();
    loop {
        tk.parse();
        if tk.empty() {
            return fail("DELTA_SkipDescription: Error during description skip");
        }
        if tk.is("}") {
            return Ok(());
        }
    }
}

/// Reads the table `name` from the text of delta.lst. Other tables are skipped.
///
/// A name that is not in the file gives a table without fields.
pub fn load(text: &str, name: &str) -> Result<Delta, LstError> {
    let mut tk = Tokens::new(text);
    let mut fields = Vec::new();
    let mut encoder = String::new();

    loop {
        tk.parse();
        if tk.empty() {
            break;
        }
        if !tk.is(name) {
            skip_description(&mut tk)?;
            continue;
        }
        let table = match layout::find(&tk.token_str()) {
            Some(t) => t,
            None => {
                return fail(format!(
                    "DELTA_ParseDescription:  Unknown data type:  {}\n",
                    tk.token_str()
                ));
            }
        };
        tk.parse();
        if tk.empty() {
            return fail(
                "DELTA_ParseDescription:  Unknown encoder :  \nValid values:\nnone\ngamedll funcname\nclientdll funcname\n",
            );
        }
        if !tk.is("none") {
            // "gamedll <function>" or "clientdll <function>": the source is ignored.
            tk.parse();
            if tk.empty() {
                return fail("DELTA_ParseDescription:  Expecting encoder\n");
            }
            encoder = tk.token_str();
        }
        loop {
            tk.parse();
            if tk.empty() || tk.is("}") {
                break;
            }
            if !tk.is("{") {
                return fail(format!(
                    "DELTA_ParseDescription:  Expecting {{, got {}\n",
                    tk.token_str()
                ));
            }
            parse_fields(&mut tk, table, &mut fields)?;
        }
    }

    // The original engine stops the server with a Sys_Error when a table has more fields than
    // DELTA_MAX_FIELDS.
    if fields.len() > super::DELTA_MAX_FIELDS {
        return fail(format!(
            "DELTA_BuildFromLinks: Too many fields in delta description {} (MAX {})\n",
            fields.len(),
            super::DELTA_MAX_FIELDS
        ));
    }
    Ok(Delta::new(name.to_string(), encoder, fields))
}

#[cfg(test)]
mod tests {
    use super::load;
    use crate::bits::{BitError, BitReader, BitWriter, SizeBuf, PAD};
    use crate::delta::{parse_delta, write_delta, DELTA_MAX_FIELDS};

    fn table_text(fields: usize) -> String {
        let mut text = String::from("custom_entity_state_t none\n{\n");
        // Fields are comma separated, with no comma after the last, as in delta.lst.
        let line = "DEFINE_DELTA( rendermode, DT_INTEGER, 8, 1.0 )";
        text.push_str(&vec![line; fields].join(",\n"));
        text.push_str("\n}\n");
        text
    }

    #[test]
    fn table_at_the_field_limit_loads() {
        let delta = load(&table_text(DELTA_MAX_FIELDS), "custom_entity_state_t").unwrap();
        assert_eq!(delta.fields().len(), DELTA_MAX_FIELDS);
    }

    /// DELTA_ParseDescription builds the description from no links, and SV_InitDeltas only looks
    /// whether there is one.
    #[test]
    fn a_table_that_the_file_does_not_have_is_empty() {
        let delta = load(&table_text(3), "usercmd_t").unwrap();
        assert_eq!((delta.fields().len(), delta.encoder.as_str()), (0, ""));
    }

    /// DELTA_ParseType, DELTA_ParseField, and DELTA_FindOffset retain the engine diagnostics for a
    /// map author's malformed delta.lst.
    #[test]
    fn parser_accepts_comments_and_case_but_reports_the_engine_errors() {
        let table = load(
            "// a table name and field name are case-insensitive\nEVENT_T none { DEFINE_DELTA( IPARAM1, DT_INTEGER, nope, 1.0 ) }",
            "event_t",
        )
        .unwrap();
        assert_eq!(
            (
                table.fields()[0].name.as_str(),
                table.fields()[0].significant_bits
            ),
            ("IPARAM1", 0),
        );
        let cases = [
            (
                "event_t none { DEFINE_DELTA( iparam1, DT_NOPE, 8, 1.0 ) }",
                "DELTA_ParseType:  Unknown type or type flag DT_NOPE\n",
            ),
            (
                "event_t none { DEFINE_DELTA( missing, DT_INTEGER, 8, 1.0 ) }",
                "DELTA_FindOffset: Couldn't find offset for missing!!!\n",
            ),
            (
                "event_t none { WRONG( iparam1, DT_INTEGER, 8, 1.0 ) }",
                "DELTA_ParseField:  Expecting DEFINE_*, got WRONG\n",
            ),
        ];
        for (text, expected) in cases {
            assert_eq!(load(text, "event_t").unwrap_err().message, expected);
        }
    }

    #[test]
    fn table_over_the_field_limit_is_rejected() {
        let err = load(&table_text(DELTA_MAX_FIELDS + 1), "custom_entity_state_t").unwrap_err();
        assert_eq!(
            err.message,
            format!(
                "DELTA_BuildFromLinks: Too many fields in delta description {} (MAX {})\n",
                DELTA_MAX_FIELDS + 1,
                DELTA_MAX_FIELDS,
            )
        );
    }

    /// An event with `iparam1` as `field`. `iparam1` is -1 and the last bytes have no NUL.
    fn round_trip(field: &str) -> Option<(Vec<u8>, Vec<u8>)> {
        let text = format!("event_t none {{ DEFINE_DELTA( iparam1, {field}, 1.0 ) }}");
        let table = load(&text, "event_t").ok()?;
        let (from, to) = ([0; 72], [0xff; 72]);
        let mut sb = SizeBuf::new(vec![0; 200 + PAD], 200, 0, 0);
        let mut w = BitWriter::start(&mut sb);
        assert_eq!(write_delta(&from, &to, false, &table, 1.0, &mut w), 1);
        w.end();
        let mut read = [0; 72];
        let mut r = BitReader::start(&sb, 0);
        let _ = parse_delta(&from, &mut read, &table, 1.0, &mut r);
        let at = table.fields()[0].offset;
        Some((sb.bytes().to_vec(), read[at..at + 4].to_vec()))
    }

    #[test]
    fn a_field_may_have_no_bits() {
        // The count of mask bytes and the mask of one field, and nothing after it.
        let none = (vec![0b1001, 0], vec![0; 4]);
        assert_eq!(round_trip("DT_INTEGER, 0"), Some(none.clone()));
        assert_eq!(round_trip("DT_ANGLE, 0"), Some(none.clone()));
        // One bit of sign. MSG_WriteSBits makes the value 0 before it takes the sign.
        assert_eq!(round_trip("DT_SIGNED | DT_INTEGER, 1"), Some(none));
    }

    #[test]
    fn every_bit_count_loads_and_an_invalid_angle_stops_in_the_writer() {
        for field in [
            "DT_INTEGER, 33",
            "DT_SIGNED | DT_INTEGER, 34",
            "DT_TIMEWINDOW_BIG, 34",
            "DT_INTEGER, -1",
            "DT_SIGNED | DT_FLOAT, 0",
            "DT_SIGNED | DT_SHORT, 96",
            "DT_BYTE, 2147483648",
            "DT_TIMEWINDOW_BIG, 0",
            "DT_ANGLE, 23",
            "DT_ANGLE, -1",
        ] {
            let text = format!("event_t none {{ DEFINE_DELTA( iparam1, {field}, 1.0 ) }}");
            assert!(load(&text, "event_t").is_ok(), "{field}");
        }
        for field in [
            "DT_INTEGER, 32",
            "DT_SIGNED | DT_INTEGER, 32",
            "DT_TIMEWINDOW_BIG, 33",
            "DT_ANGLE, 22",
        ] {
            assert!(round_trip(field).is_some(), "{field}");
        }
        // One bit of sign and 32 of value.
        let (sent, read) = round_trip("DT_SIGNED | DT_INTEGER, 33").unwrap();
        assert_eq!(sent.len(), (3usize + 8 + 33).div_ceil(8));
        assert_eq!(read, round_trip("DT_INTEGER, 32").unwrap().1);
        // These two do not use the number.
        assert!(round_trip("DT_TIMEWINDOW_8, 99").is_some());
        assert!(round_trip("DT_STRING, -1").is_some());
    }

    /// Bad delta.lst bit counts are not a Rust panic. The original engine leaves the bad write
    /// counts to MSG_WriteBits and only raises its own Sys_Error for an angle over 22 bits.
    #[test]
    fn bad_bit_counts_do_not_panic_the_writer() {
        for field in [
            "DT_INTEGER, 33",
            "DT_SIGNED | DT_INTEGER, 34",
            "DT_BYTE, -1",
            "DT_SIGNED | DT_INTEGER, 0",
            "DT_TIMEWINDOW_BIG, 0",
            "DT_ANGLE, -1",
            "DT_ANGLE, 23",
        ] {
            let result = std::panic::catch_unwind(|| round_trip(field));
            assert!(
                result.is_ok(),
                "{field} must not abort the server: {result:?}"
            );
        }

        let table = load(
            "event_t none { DEFINE_DELTA( iparam1, DT_ANGLE, 23, 1.0 ) }",
            "event_t",
        )
        .unwrap();
        let mut sb = SizeBuf::new(vec![0; 200 + PAD], 200, 0, 0);
        let mut w = BitWriter::start(&mut sb);
        write_delta(&[0; 72], &[0xff; 72], false, &table, 1.0, &mut w);
        assert_eq!(w.error(), Some(BitError::WriteBitAngle(23)));
        assert_eq!(
            w.error().unwrap().message(),
            "MSG_WriteBitAngle: Can't write bit angle with more than 22 bits precision\n"
        );
    }

    #[test]
    fn a_string_field_ends_with_its_struct() {
        let text = "event_t none { DEFINE_DELTA( bparam2, DT_STRING, 1, 1.0 ) }";
        let table = load(text, "event_t").unwrap();
        let mut sb = SizeBuf::new(vec![0; 200 + PAD], 200, 0, 0);
        let mut w = BitWriter::start(&mut sb);
        assert_eq!(
            write_delta(&[0; 72], &[1; 72], false, &table, 1.0, &mut w),
            1
        );
        w.end();
        // 3 bits of count, 8 of mask, four characters and the NUL.
        assert_eq!(sb.cursize(), (3usize + 8 + 5 * 8).div_ceil(8));
    }
}
