use std::time::{Duration, Instant};

use gs_voice::{
    kind_of_version, packet, Config, Converter, Job, Kind, OpusDecoder, OpusEncoder, Rate,
    SpeexDecoder, SpeexEncoder, Worker, FRAME, SHIPPED, SPEEX_FRAME_BYTES,
};

/// The CRC32 of zlib, written out here so that the packets are checked against a second one.
fn crc(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = crc >> 1 ^ 0xEDB8_8320 & 0u32.wrapping_sub(crc & 1);
        }
    }
    !crc
}

/// A packet with `body` behind the sender id, and the checksum.
fn sealed(body: &[u8]) -> Vec<u8> {
    let mut packet = vec![0x11, 0x00, 0x00, 0x00, 0x01, 0x00, 0x10, 0x01];
    packet.extend_from_slice(body);
    let sum = crc(&packet);
    packet.extend_from_slice(&sum.to_le_bytes());
    packet
}

#[test]
fn a_packet_is_laid_out_as_built_by_hand() {
    assert_eq!(crc(b"123456789"), 0xCBF4_3926);
    let records = [3, 0, 7, 0, 0xAA, 0xBB, 0xCC, 0xFF, 0xFF];
    // Sample rate 24000, then the Opus payload of 9 bytes.
    let want = sealed(&[&[11, 0xC0, 0x5D, 6, 9, 0][..], &records].concat());
    assert_eq!(packet::build(&records), want);
    assert_eq!(packet::payload(&want), Some(&records[..]));
    // The sample rate may be missing, and the two retired tags stand alone.
    let plain = sealed(&[4, 5, 6, 2, 0, 1, 2]);
    assert_eq!(packet::payload(&plain), Some(&[1, 2][..]));
}

#[test]
fn a_packet_with_a_wrong_checksum_or_layout_is_not_read() {
    let good = sealed(&[11, 0xC0, 0x5D, 6, 2, 0, 1, 2]);
    for i in 0..good.len() {
        let mut bad = good.clone();
        bad[i] ^= 0x40;
        assert_eq!(packet::payload(&bad), None, "byte {i}");
    }
    for len in 0..good.len() {
        assert_eq!(packet::payload(&good[..len]), None, "{len} bytes");
    }
    for body in [&[][..], &[11, 0], &[6, 3, 0, 1, 2], &[6, 0], &[9, 1, 2, 3]] {
        assert_eq!(packet::payload(&sealed(body)), None, "{body:?}");
    }
}

/// A 440 Hz tone, one second.
fn tone() -> Vec<i16> {
    let at = |i: usize| (i as f64 * 440.0 * std::f64::consts::TAU / 8000.0).sin();
    (0..8000).map(|i| (8000.0 * at(i)) as i16).collect()
}

fn loudness(pcm: &[i16]) -> f64 {
    (pcm.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / pcm.len() as f64).sqrt()
}

/// The frequency with the most power, looked for in steps of 1 Hz.
fn pitch(pcm: &[i16]) -> u32 {
    let power = |hz: u32| {
        let step = f64::from(hz) * std::f64::consts::TAU / 8000.0;
        let (mut re, mut im) = (0.0, 0.0);
        for (i, &s) in pcm.iter().enumerate() {
            let (sin, cos) = (step * i as f64).sin_cos();
            re += f64::from(s) * cos;
            im += f64::from(s) * sin;
        }
        re * re + im * im
    };
    (50..3900)
        .map(|hz| (hz, power(hz)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map_or(0, |(hz, _)| hz)
}

/// The first 100 ms are left out: the codecs start from silence there.
fn assert_is_the_tone(heard: &[i16]) {
    assert!(heard.len() >= 7500, "{} samples", heard.len());
    let settled = &heard[800..];
    assert!((438..=442).contains(&pitch(settled)), "{}", pitch(settled));
    let ratio = loudness(settled) / loudness(&tone()[800..]);
    assert!((0.7..1.3).contains(&ratio), "loudness {ratio}");
}

/// The tone as an old client sends it, five frames to a packet.
fn speex_packets() -> Vec<Vec<u8>> {
    let mut encoder = SpeexEncoder::new().expect("an encoder");
    let pcm = tone();
    let (frames, _) = pcm.as_chunks::<FRAME>();
    let frames: Vec<_> = frames.iter().map(|f| encoder.encode(f)).collect();
    frames.chunks(5).map(|c| c.concat()).collect()
}

fn record(sequence: u16, opus: &[u8]) -> Vec<u8> {
    let size = (opus.len() as u16).to_le_bytes();
    [&size[..], &sequence.to_le_bytes(), opus].concat()
}

/// The tone as a new client sends it.
fn opus_packets() -> Vec<Vec<u8>> {
    let mut encoder = OpusEncoder::new().expect("an encoder");
    let pcm = tone();
    let (frames, _) = pcm.as_chunks::<FRAME>();
    let records: Vec<_> = (0u16..)
        .zip(frames)
        .map(|(n, frame)| {
            let mut out = [0; 400];
            let len = encoder.encode(frame, &mut out).expect("a frame");
            record(n, &out[..len])
        })
        .collect();
    records
        .chunks(5)
        .map(|c| packet::build(&c.concat()))
        .collect()
}

fn speex_sound(decoder: &mut SpeexDecoder, data: &[u8]) -> Vec<i16> {
    let (frames, rest) = data.as_chunks::<SPEEX_FRAME_BYTES>();
    assert!(rest.is_empty(), "whole frames");
    let decode = |f| decoder.decode(f).expect("a frame");
    frames.iter().flat_map(decode).collect()
}

#[test]
fn an_old_speaker_is_heard_by_a_new_client() {
    let mut converter = Converter::default();
    let mut decoder = OpusDecoder::new().expect("a decoder");
    let (mut heard, mut sequence) = (Vec::new(), 0u16);
    for (number, data) in (1..).zip(speex_packets()) {
        let out = converter.convert(Kind::Speex, number, &data);
        assert!(out.len() <= Kind::Opus.limits().0, "{}", out.len());
        let mut records = packet::payload(&out).expect("a voice packet");
        while !records.is_empty() {
            let size = usize::from(u16::from_le_bytes([records[0], records[1]]));
            assert_eq!(records[2..4], sequence.to_le_bytes());
            decoder.decode(&records[4..4 + size], &mut heard);
            records = &records[4 + size..];
            sequence += 1;
        }
    }
    assert_eq!(sequence, 50);
    assert_is_the_tone(&heard);
}

#[test]
fn a_new_speaker_is_heard_by_an_old_client() {
    let mut converter = Converter::default();
    let mut decoder = SpeexDecoder::new().expect("a decoder");
    let mut heard = Vec::new();
    for (number, data) in (1..).zip(opus_packets()) {
        let out = converter.convert(Kind::Opus, number, &data);
        assert_eq!(out.len(), 5 * SPEEX_FRAME_BYTES);
        heard.extend(speex_sound(&mut decoder, &out));
    }
    assert_is_the_tone(&heard);
}

#[test]
fn lost_silent_and_last_records_give_their_time() {
    let mut encoder = OpusEncoder::new().expect("an encoder");
    let mut out = [0; 400];
    let len = encoder.encode(&[0; FRAME], &mut out).expect("a frame");
    let opus = &out[..len];
    let frames = |c: &mut Converter, number, records: &[u8]| {
        c.convert(Kind::Opus, number, &packet::build(records)).len() / SPEEX_FRAME_BYTES
    };
    let mut c = Converter::default();
    assert_eq!(frames(&mut c, 1, &record(0, opus)), 1);
    // Records 1 and 2 were lost.
    assert_eq!(frames(&mut c, 2, &record(3, opus)), 3);
    // No more than ten are made up.
    assert_eq!(frames(&mut c, 3, &record(1000, opus)), 11);
    // An empty record is a frame of silence.
    assert_eq!(frames(&mut c, 4, &record(1001, &[])), 1);
    // A lower number is a new start, and so is the end marker.
    assert_eq!(frames(&mut c, 5, &record(0, opus)), 1);
    let last = [record(1, opus), vec![0xFF, 0xFF]].concat();
    assert_eq!(frames(&mut c, 6, &last), 1);
    assert_eq!(frames(&mut c, 7, &record(500, opus)), 1);
    // Packets that nobody needed passed by: nothing is made up for them.
    assert_eq!(frames(&mut c, 20, &record(600, opus)), 1);
    // A packet of empty records cannot ask for more than two seconds.
    let many: Vec<u8> = (0..230u16).flat_map(|n| record(n, &[])).collect();
    assert!(frames(&mut c, 21, &many) <= 16384 / FRAME);
}

#[test]
fn a_packet_is_limited_in_size_and_rate() {
    for (kind, most, a_second) in [(Kind::Speex, 228, 2014), (Kind::Opus, 960, 3100)] {
        assert_eq!(kind.limits(), (most, a_second));
        let mut rate = Rate::default();
        // Packets of the most bytes, however fast, stay under the rate.
        assert!((0..100).all(|_| rate.allow(10.0, most, kind)));
        assert!(!rate.allow(10.0, most + 1, kind));
        // What is refused counts too: after two seconds worth of it, nothing passes for a
        // while.
        assert!(!rate.allow(10.0, 2 * a_second as usize, kind));
        assert!(!rate.allow(10.0, 1, kind));
        assert!(!rate.allow(10.1, 1, kind));
        assert!(rate.allow(20.0, most, kind));
    }
}

#[test]
fn the_game_version_names_the_kind() {
    assert_eq!(kind_of_version("1.1.2.7,48,8684"), Some(Kind::Opus));
    assert_eq!(kind_of_version("1.1.2.6,48,4554"), None);
    assert_eq!(kind_of_version("1.1.2.6,48,4555"), Some(Kind::Opus));
    assert_eq!(
        kind_of_version("1.1.2.7/Stdio,48, 8684 (beta)"),
        Some(Kind::Opus)
    );
    for nothing in [
        "",
        ",",
        "8684",
        "1.1,48,",
        "1.1,48,x",
        "1,99999999999999999999",
    ] {
        assert_eq!(kind_of_version(nothing), None, "{nothing:?}");
    }
}

#[test]
fn the_shipped_file_reads_as_the_defaults() {
    assert_eq!(Config::parse(SHIPPED), (Config::default(), Vec::new()));
    let (config, wrong) =
        Config::parse("enabled = true\ndefault_codec = \"opus\"\nhltv_codec = \"speex\"");
    let want = Config {
        enabled: true,
        default_codec: Kind::Opus,
        hltv_codec: Kind::Speex,
    };
    assert_eq!((config, wrong), (want, Vec::new()));
}

#[test]
fn a_wrong_value_gives_one_line_and_the_default() {
    let cases = [
        (
            "enabled = 1",
            "voice.toml: enabled: must be true or false, using the default",
        ),
        (
            "default_codec = \"silk\"",
            "voice.toml: default_codec: must be \"speex\" or \"opus\", using the default",
        ),
        ("volume = 2", "voice.toml: \"volume\": no such setting"),
    ];
    for (text, line) in cases {
        assert_eq!(Config::parse(text), (Config::default(), vec![line.into()]));
    }
    let (config, wrong) = Config::parse("enabled = true\nnot toml");
    assert_eq!((config, wrong.len()), (Config::default(), 1));
    assert!(wrong[0].starts_with("voice.toml: line 2: "), "{}", wrong[0]);
}

/// Random bytes, the same in each run.
struct Noise(u64);

impl Noise {
    fn next(&mut self) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 as usize
    }

    fn bytes(&mut self, most: usize) -> Vec<u8> {
        let len = self.next() % (most + 1);
        (0..len).map(|_| self.next() as u8).collect()
    }
}

#[test]
fn random_and_cut_off_packets_do_no_harm() {
    let mut noise = Noise(0x9E37_79B9_7F4A_7C15);
    let mut converter = Converter::default();
    let good = (
        opus_packets().swap_remove(0),
        speex_packets().swap_remove(0),
    );
    for number in 0..4000u64 {
        let mut data = noise.bytes(1000);
        let kind = [Kind::Speex, Kind::Opus][noise.next() % 2];
        // Half of them get past the checksum, to reach the records and the codecs.
        match noise.next() % 4 {
            0 => {}
            1 => {
                let len = (data.len() as u16).to_le_bytes();
                data = packet::build(&[&len[..], &data].concat());
            }
            2 => data = packet::build(&data),
            _ => {
                let whole = if kind == Kind::Opus { &good.0 } else { &good.1 };
                data = whole[..noise.next() % whole.len()].to_vec();
                if data.len() > 8 {
                    let at = noise.next() % data.len();
                    data[at] ^= noise.next() as u8;
                    let sum = crc(&data);
                    data.extend_from_slice(&sum.to_le_bytes());
                }
            }
        }
        let out = converter.convert(kind, number, &data);
        assert!(out.len() <= 4096 + 18, "{}", out.len());
        let _ = packet::payload(&data);
        let text = String::from_utf8_lossy(&data);
        let _ = (Config::parse(&text), kind_of_version(&text));
    }
}

fn wait(worker: &Worker) -> gs_voice::Done {
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(done) = worker.take() {
            return done;
        }
        assert!(Instant::now() < end, "no result");
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn the_thread_keeps_the_order_and_one_state_for_each_speaker() {
    let worker = Worker::start().expect("a thread");
    let packets = speex_packets();
    let job = |speaker, number: u64| Job {
        speaker,
        stamp: number * 2 + u64::from(speaker),
        connection: 1,
        number,
        from: Kind::Speex,
        listeners: 2,
        data: packets[number as usize - 1].clone(),
    };
    let mut alone = Converter::default();
    for number in 1..=4 {
        assert!(worker.send(job(0, number)));
        assert!(worker.send(job(31, number)));
    }
    for number in 1..=4 {
        let want = alone.convert(Kind::Speex, number, &packets[number as usize - 1]);
        for speaker in [0u8, 31] {
            let done = wait(&worker);
            assert_eq!(done.stamp, number * 2 + u64::from(speaker));
            assert_eq!(done.data, want);
        }
    }
}

/// `cargo test --release -p gs-voice -- --ignored --nocapture`
#[test]
#[ignore = "measures"]
fn cost_of_32_speakers() {
    for (kind, packets) in [(Kind::Speex, speex_packets()), (Kind::Opus, opus_packets())] {
        let mut speakers: Vec<Converter> = (0..32).map(|_| Converter::default()).collect();
        let mut times = Vec::new();
        for (number, data) in (1..).zip(&packets) {
            for speaker in &mut speakers {
                let start = Instant::now();
                let out = speaker.convert(kind, number, data);
                times.push(start.elapsed());
                assert!(!out.is_empty());
            }
        }
        times.sort();
        let sum: Duration = times.iter().sum();
        println!(
            "from {kind:?}, 100 ms packets: mean {:?}, 99th {:?}, max {:?}",
            sum / times.len() as u32,
            times[times.len() * 99 / 100],
            times[times.len() - 1]
        );
    }
}
