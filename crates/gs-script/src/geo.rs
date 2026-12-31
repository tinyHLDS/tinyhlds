//! `hl.geo`: where an address is, from a `.mmdb` file that the owner puts in
//! `addons/th/data`. It is read on a thread of its own, whole, so a later look up reads
//! only memory.

use gs_proto::text::Text as _;
use std::ffi::{c_int, CStr};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use gs_engine::log::Level;
use luajit_sys::*;
use serde_json::Value;

use crate::api::{arg_bytes, guarded_raw};
use crate::hub::lock;
use crate::saving::push_bytes;

const MAX_FILE: u64 = 512 << 20;

type Reader = Arc<maxminddb::Reader<Vec<u8>>>;

#[derive(Default)]
enum State {
    #[default]
    None,
    Loading(JoinHandle<Result<Reader, String>>),
    Ready(Reader),
}

#[derive(Default)]
pub(crate) struct Geo {
    state: Mutex<State>,
    /// Why there is no data was said.
    told: Mutex<bool>,
}

/// The city file, else the country file, else the first `.mmdb` of the folder by name.
fn file_in(data: &Path) -> Option<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(data)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "mmdb") && p.is_file())
        .collect();
    files.sort();
    ["GeoLite2-City.mmdb", "GeoLite2-Country.mmdb"]
        .iter()
        .find_map(|n| files.iter().find(|p| p.ends_with(n)).cloned())
        .or_else(|| files.into_iter().next())
}

fn read(path: &Path) -> Result<Reader, String> {
    let fail = |e: String| format!("{}: {e}", path.display());
    let size = path.metadata().map_err(|e| fail(e.to_string()))?.len();
    if size > MAX_FILE {
        return Err(fail("too large".to_string()));
    }
    maxminddb::Reader::open_readfile(path)
        .map(Arc::new)
        .map_err(|e| fail(e.to_string()))
}

impl Geo {
    /// Starts reading the file of the folder `data`, when there is one.
    pub(crate) fn start(&self, data: &Path) {
        // What is read, or being read, stays: a new file takes a restart.
        if !matches!(*lock(&self.state), State::None) {
            return;
        }
        let Some(path) = file_in(data) else {
            return;
        };
        let spawned = std::thread::Builder::new()
            .name("th-geo".into())
            .spawn(move || read(&path));
        if let Ok(thread) = spawned {
            *lock(&self.state) = State::Loading(thread);
            *lock(&self.told) = false;
        }
    }

    /// The data, waiting for it when `wait`. None while it is read, or when there is none;
    /// the reason for having none comes once.
    fn get(&self, wait: bool) -> (Option<Reader>, Option<String>) {
        let mut state = lock(&self.state);
        let why = match std::mem::take(&mut *state) {
            State::Ready(reader) => {
                *state = State::Ready(Arc::clone(&reader));
                return (Some(reader), None);
            }
            State::Loading(thread) if !wait && !thread.is_finished() => {
                *state = State::Loading(thread);
                return (None, None);
            }
            State::Loading(thread) => match thread.join() {
                Ok(Ok(reader)) => {
                    *state = State::Ready(Arc::clone(&reader));
                    return (Some(reader), None);
                }
                Ok(Err(e)) => e,
                Err(_) => "the file cannot be read".to_string(),
            },
            State::None => "there is no .mmdb file in addons/th/data".to_string(),
        };
        let told = std::mem::replace(&mut *lock(&self.told), true);
        (None, (!told).then_some(why))
    }
}

/// ISO 3166-1: each entry is the two letter code and the three letter code.
const THREE: &str = "\
ADAND AEARE AFAFG AGATG AIAIA ALALB AMARM AOAGO AQATA ARARG ASASM ATAUT AUAUS AWABW \
AXALA AZAZE BABIH BBBRB BDBGD BEBEL BFBFA BGBGR BHBHR BIBDI BJBEN BLBLM BMBMU BNBRN \
BOBOL BQBES BRBRA BSBHS BTBTN BVBVT BWBWA BYBLR BZBLZ CACAN CCCCK CDCOD CFCAF CGCOG \
CHCHE CICIV CKCOK CLCHL CMCMR CNCHN COCOL CRCRI CUCUB CVCPV CWCUW CXCXR CYCYP CZCZE \
DEDEU DJDJI DKDNK DMDMA DODOM DZDZA ECECU EEEST EGEGY EHESH ERERI ESESP ETETH FIFIN \
FJFJI FKFLK FMFSM FOFRO FRFRA GAGAB GBGBR GDGRD GEGEO GFGUF GGGGY GHGHA GIGIB GLGRL \
GMGMB GNGIN GPGLP GQGNQ GRGRC GSSGS GTGTM GUGUM GWGNB GYGUY HKHKG HMHMD HNHND HRHRV \
HTHTI HUHUN IDIDN IEIRL ILISR IMIMN ININD IOIOT IQIRQ IRIRN ISISL ITITA JEJEY JMJAM \
JOJOR JPJPN KEKEN KGKGZ KHKHM KIKIR KMCOM KNKNA KPPRK KRKOR KWKWT KYCYM KZKAZ LALAO \
LBLBN LCLCA LILIE LKLKA LRLBR LSLSO LTLTU LULUX LVLVA LYLBY MAMAR MCMCO MDMDA MEMNE \
MFMAF MGMDG MHMHL MKMKD MLMLI MMMMR MNMNG MOMAC MPMNP MQMTQ MRMRT MSMSR MTMLT MUMUS \
MVMDV MWMWI MXMEX MYMYS MZMOZ NANAM NCNCL NENER NFNFK NGNGA NINIC NLNLD NONOR NPNPL \
NRNRU NUNIU NZNZL OMOMN PAPAN PEPER PFPYF PGPNG PHPHL PKPAK PLPOL PMSPM PNPCN PRPRI \
PSPSE PTPRT PWPLW PYPRY QAQAT REREU ROROU RSSRB RURUS RWRWA SASAU SBSLB SCSYC SDSDN \
SESWE SGSGP SHSHN SISVN SJSJM SKSVK SLSLE SMSMR SNSEN SOSOM SRSUR SSSSD STSTP SVSLV \
SXSXM SYSYR SZSWZ TCTCA TDTCD TFATF TGTGO THTHA TJTJK TKTKL TLTLS TMTKM TNTUN TOTON \
TRTUR TTTTO TVTUV TWTWN TZTZA UAUKR UGUGA UMUMI USUSA UYURY UZUZB VAVAT VCVCT VEVEN \
VGVGB VIVIR VNVNM VUVUT WFWLF WSWSM XKXKX YEYEM YTMYT ZAZAF ZMZMB ZWZWE";

fn three(two: &str) -> Option<&'static str> {
    THREE
        .split_ascii_whitespace()
        .find(|e| e.starts_with(two) && two.len() == 2)
        .map(|e| &e[2..])
}

/// The name in the language `code` where the data has it, else in English.
fn name<'a>(of: &'a Value, code: &str) -> Option<&'a str> {
    let names = of.get("names")?.as_object()?;
    let code = match code {
        "cn" => "zh",
        "bp" => "pt",
        other => other,
    };
    names
        .get(code)
        .or_else(|| {
            names
                .iter()
                .find(|(k, _)| !code.is_empty() && k.split('-').next() == Some(code))
                .map(|(_, v)| v)
        })
        .or_else(|| names.get("en"))?
        .as_str()
}

/// What the entry says, as the fields of `hl.geo`.
fn fields(entry: &Value, code: &str) -> Vec<(&'static CStr, Field)> {
    let mut out = Vec::new();
    let mut text = |key, value: Option<&str>| {
        if let Some(value) = value {
            out.push((key, Field::Text(value.to_string())));
        }
    };
    if let Some(country) = entry.get("country").or(entry.get("registered_country")) {
        let two = country.get("iso_code").and_then(Value::as_str);
        text(c"code", two);
        text(c"code3", two.and_then(three));
        text(c"country", name(country, code));
    }
    if let Some(continent) = entry.get("continent") {
        text(
            c"continent_code",
            continent.get("code").and_then(Value::as_str),
        );
        text(c"continent", name(continent, code));
    }
    if let Some(region) = entry.get("subdivisions").and_then(|s| s.get(0)) {
        text(
            c"region_code",
            region.get("iso_code").and_then(Value::as_str),
        );
        text(c"region", name(region, code));
    }
    if let Some(city) = entry.get("city") {
        text(c"city", name(city, code));
    }
    if let Some(location) = entry.get("location") {
        text(
            c"time_zone",
            location.get("time_zone").and_then(Value::as_str),
        );
        for (key, field) in [(c"latitude", "latitude"), (c"longitude", "longitude")] {
            if let Some(n) = location.get(field).and_then(Value::as_f64) {
                out.push((key, Field::Number(n)));
            }
        }
    }
    out
}

enum Field {
    Text(String),
    Number(f64),
}

/// An address as a player has it, with or without a port.
fn address(text: &str) -> Option<IpAddr> {
    text.parse::<IpAddr>()
        .ok()
        .or_else(|| text.parse::<std::net::SocketAddr>().ok().map(|a| a.ip()))
        .map(|a| a.to_canonical())
}

/// `geo(address, language)`.
unsafe extern "C-unwind" fn geo(l: *mut lua_State) -> lua_Ret {
    guarded_raw(l, |host, l| {
        lua_settop(l, 2);
        let data = crate::life::managed(host, "geo")?;
        let ip = address(&gs_proto::text::decode(arg_bytes(l, 1)?));
        let code = gs_proto::text::decode(arg_bytes(l, 2)?).into_owned();
        // Only a script that loads may wait for the file.
        let (reader, why) = data.addon.geo.get(host.long.is_some());
        if let Some(why) = why {
            (host.log)(Level::Info, &format!("tinyhlds: th: hl.geo: {why}"));
        }
        let entry = reader
            .zip(ip)
            .and_then(|(reader, ip)| reader.lookup(ip).ok()?.decode::<Value>().ok()?);
        let Some(entry) = entry else {
            lua_pushnil(l);
            return Ok(1);
        };
        let fields = fields(&entry, &code);
        lua_createtable(l, 0, fields.len() as c_int);
        for (key, value) in fields {
            match value {
                Field::Text(s) => push_bytes(l, &s.raw()),
                Field::Number(n) => lua_pushnumber(l, n),
            }
            lua_setfield(l, -2, key.as_ptr());
        }
        Ok(1)
    })
}

pub(crate) const FUNCTIONS: [(&CStr, lua_CFunction); 1] = [(c"geo", geo)];
