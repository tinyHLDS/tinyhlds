//! Writes the level a `changelevel2` leaves: `SAVE/<map>.HL1`, the level's state, and
//! `SAVE/<map>.HL3`, the entities that have left it.
//!
//! The original means to write the header, the token list, the entity table and the data. As built
//! it takes the data's size before it writes the entities and loses the token list to one zero
//! byte, and then crashes on its own file. The file here is the one it means to write, which is the
//! one ParseSaveTables reads.

use gs_hooks::save::{SaveData, SaveGame, Value, FENTTABLE_PLAYER, FENTTABLE_REMOVED};
use gs_hooks::surface::EngineApi;
use gs_proto::text::Text as _;

/// SAVEFILE_HEADER and SAVEGAME_VERSION of a level's file.
const MAGIC: &[u8; 8] = b"VALV\x71\0\0\0";

/// What SAVE_HEADER takes from the engine.
pub(crate) struct LevelHeader {
    pub skill: i32,
    pub time: f32,
    pub map: String,
    pub sky_name: String,
    pub sky_color: [i32; 3],
    pub sky_vec: [f32; 3],
    pub light_styles: Vec<String>,
}

/// A char array of a save struct, as Q_strncpy fills a zeroed one.
fn chars<const N: usize>(text: &str) -> [u8; N] {
    let mut out = [0; N];
    let text = text.raw();
    let len = text.len().min(N - 1);
    out[..len].copy_from_slice(&text[..len]);
    out
}

/// The entity table row `id`, gEntityTableDescription.
fn write_row(save: &mut SaveData, id: usize) {
    let row = save.table[id].clone();
    let fields = [
        ("id", Value::Int(id as i32)),
        ("location", Value::Int(row.location)),
        ("size", Value::Int(row.size)),
        ("flags", Value::Int(row.flags as i32)),
        ("classname", Value::Str(&row.classname)),
    ];
    save.write_fields("ETABLE", &fields);
}

/// The two files of the level: `.HL1` and `.HL3`. `edicts` is `num_edicts`.
pub(crate) fn level_files<G: SaveGame>(
    eng: &mut dyn EngineApi,
    game: &mut G,
    edicts: usize,
    header: &LevelHeader,
) -> (Vec<u8>, Vec<u8>) {
    let max_clients = usize::from(eng.max_clients());
    let mut save = SaveData::new(edicts, eng.time());
    game.parms_change_level(eng, &mut save);
    // The header's own time is written as it is.
    save.time = 0.0;
    // Every member is set here, so no unset bytes can reach the file.
    let map = chars::<32>(&header.map);
    let sky = chars::<32>(&header.sky_name);
    let styles = header.light_styles.iter().enumerate();
    let styles: Vec<(usize, &String)> = styles.filter(|(_, s)| !s.is_empty()).collect();
    let fields = [
        ("skillLevel", Value::Int(header.skill)),
        ("entityCount", Value::Int(edicts as i32)),
        ("connectionCount", Value::Int(save.connections.len() as i32)),
        ("lightStyleCount", Value::Int(styles.len() as i32)),
        ("time", Value::Time(header.time)),
        ("mapName", Value::Chars(&map)),
        ("skyName", Value::Chars(&sky)),
        ("skyColor_r", Value::Int(header.sky_color[0])),
        ("skyColor_g", Value::Int(header.sky_color[1])),
        ("skyColor_b", Value::Int(header.sky_color[2])),
        ("skyVec_x", Value::Float(header.sky_vec[0])),
        ("skyVec_y", Value::Float(header.sky_vec[1])),
        ("skyVec_z", Value::Float(header.sky_vec[2])),
    ];
    save.write_fields("Save Header", &fields);
    save.time = header.time;

    for connection in save.connections.clone() {
        let map = chars::<32>(&connection.map);
        let landmark = chars::<32>(&connection.landmark);
        let fields = [
            ("mapName", Value::Chars(&map)),
            ("landmarkName", Value::Chars(&landmark)),
            ("pentLandmark", Value::Entity(Some(connection.landmark_ent))),
            ("vecLandmarkOrigin", Value::Vector(connection.origin)),
        ];
        save.write_fields("ADJACENCY", &fields);
    }
    for (index, style) in styles {
        let style = chars::<64>(style);
        let fields = [
            ("index", Value::Int(index as i32)),
            ("style", Value::Chars(&style)),
        ];
        save.write_fields("LIGHTSTYLE", &fields);
    }

    for i in 0..edicts {
        let ent = i as u16;
        save.table[i].location = save.data.len() as i32;
        if eng.ent(ent).is_some() {
            game.save_entity(eng, ent, &mut save);
            if (1..=max_clients).contains(&i) {
                save.table[i].flags |= FENTTABLE_PLAYER;
            }
        }
    }
    let data_len = save.data.len();
    for i in 0..edicts {
        write_row(&mut save, i);
    }

    // The table goes before the data: ParseSaveTables reads it first, and the rows'
    // places are counted from its end.
    let (data, table) = save.data.split_at(data_len);
    let tokens = save.token_list();
    let mut file = MAGIC.to_vec();
    for n in [
        save.data.len(),
        edicts,
        gs_hooks::save::SAVE_TOKENS,
        tokens.len(),
    ] {
        file.extend_from_slice(&(n as i32).to_le_bytes());
    }
    for part in [&tokens, table, data] {
        file.extend_from_slice(part);
    }

    let rows = (0..edicts).filter(|&i| save.table[i].flags & FENTTABLE_REMOVED != 0);
    let removed: Vec<i32> = rows.map(|i| i as i32).collect();
    let mut patch = (removed.len() as i32).to_le_bytes().to_vec();
    patch.extend(removed.iter().flat_map(|n| n.to_le_bytes()));
    (file, patch)
}
