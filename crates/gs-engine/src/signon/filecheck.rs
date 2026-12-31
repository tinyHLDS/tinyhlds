//! The files of `filecheck.toml` in a client's sign-on: its answers, and the commands of the
//! checks that they matched, which run when it spawns.

use gs_proto::text::Text as _;
use std::collections::HashSet;

use super::*;
use crate::filecheck::{command_line, is_added, Match, Values};

/// What a client has answered for the checked files of a map.
#[derive(Default)]
pub(super) struct Answers {
    /// The map whose resource list the client asked for, by its spawncount.
    asked: Option<u32>,
    /// The map that `matches` are of, from the answer until the spawn.
    answered: Option<u32>,
    /// The checks that matched, each with the hash of the answer.
    matches: Vec<(Match, u32)>,
    /// Those of the answer that is being read.
    found: Vec<(Match, u32)>,
}

impl Answers {
    pub(super) fn sent_resources(&mut self, info: &SignonInfo) {
        self.asked = Some(info.spawncount);
    }
}

/// Whether the server compares the game's own files with a client's.
fn compares(cvars: &Cvars) -> bool {
    cvars.float(CvarRef::Name("mp_consistency")) != 0.0
}

impl Client {
    /// `consistency_response`, with each hash compared inside its hook. The added files are
    /// matched with their checks instead, and the game does not hear of them.
    pub(super) fn consistency_reply<G: GameDll + GameView>(
        &mut self,
        info: &SignonInfo,
        eng: &mut SignonApi<'_>,
        game: &mut GameSide<G>,
        msg: &mut NetMessage,
    ) -> Result<(), Inconsistent> {
        let player = (self.slot + 1) as u16;
        let checks = info.data.filecheck.as_deref();
        // With `mp_consistency` 0 a client is asked for the added files only.
        let originals = checks.is_none() || compares(eng.cvars);
        // A reply that was not asked for matches no check and tells no script.
        let asked = self.unanswered_check;
        let found = &mut self.file_answers.found;
        found.clear();
        // The answer before, which a client gives again for a file that it does not have.
        let mut before = 0;
        let mut cx = NetCtx {
            eng,
            game,
            rest: (),
        };
        consistency_response(info, msg, originals, &mut |index, hash| {
            let resource = &info.data.resources[index];
            let previous = before;
            before = hash;
            if let Some(checks) = checks {
                if is_added(resource) {
                    let Some(name) = checks.name(resource).filter(|_| asked) else {
                        // The first file only starts the chain.
                        return false;
                    };
                    // Nothing before it: the answers are not in the order of the list.
                    if previous == 0 {
                        return differs_from(hash, resource);
                    }
                    let shown = hash.swap_bytes();
                    net::file_response::dispatch_split(
                        &mut cx,
                        player,
                        name,
                        shown,
                        |_, _, _, shown| {
                            let hash = shown.swap_bytes();
                            let matched = checks.matches(resource, hash, previous);
                            found.extend(matched.into_iter().map(|m| (m, hash)));
                        },
                    );
                    return false;
                }
                if !originals {
                    return false;
                }
            }
            net::check_consistency_response::dispatch_split(
                &mut cx,
                player,
                index as u32,
                hash,
                |_, _, _, hash| differs_from(hash, &info.data.resources[index]),
            )
        })
    }

    /// The reply was good. It answers the checked files when the client was asked for them.
    pub(super) fn accept_answers(&mut self, info: &SignonInfo) {
        let asked = std::mem::replace(&mut self.unanswered_check, false);
        let answers = &mut self.file_answers;
        if !asked || info.data.filecheck.is_none() {
            return;
        }
        if answers.answered != Some(info.spawncount) {
            answers.matches.clear();
            answers.answered = Some(info.spawncount);
        }
        // A second answer adds to the first, so that it takes nothing back.
        let have: HashSet<Match> = answers.matches.iter().map(|&(m, _)| m).collect();
        let new = answers.found.drain(..).filter(|(m, _)| !have.contains(m));
        answers.matches.extend(new);
    }

    /// Whether the client spawns without having asked for the map's resources, so that it was
    /// never asked for its files.
    pub(super) fn files_not_asked(&self, info: &SignonInfo) -> bool {
        info.data.filecheck.is_some()
            && info.max_clients > 1
            && !self.proxy
            && self.file_answers.asked != Some(info.spawncount)
    }

    /// Runs the commands of the checks that the client's answers matched, in the order of the
    /// files and their checks, up to the first with `stop`.
    pub(super) fn run_file_checks<G: GameDll + GameView>(
        &mut self,
        sh: &Shared,
        eng: &mut SignonApi<'_>,
        game: &mut GameSide<G>,
    ) {
        let Some(checks) = sh.info.data.filecheck.as_deref() else {
            return;
        };
        if self.file_answers.answered.take() != Some(sh.info.spawncount) {
            return;
        }
        let matches = std::mem::take(&mut self.file_answers.matches);
        let player = (self.slot + 1) as u16;
        let mut cx = NetCtx {
            eng,
            game,
            rest: (),
        };
        net::file_checks_done::dispatch_split(&mut cx, player, |_, _| {});
        let mut queued = false;
        for (matched, hash) in matches {
            let Some((file, template, stop)) = checks.check(matched) else {
                continue;
            };
            if !template.is_empty() {
                let info = &cx.eng.infos[self.slot];
                let steamid = info.id_string(cx.eng.hooks, lan(cx.eng.cvars));
                let ip = info.address.map(|a| a.ip().to_string()).unwrap_or_default();
                let command = command_line(
                    template,
                    &Values {
                        file,
                        hash,
                        id: self.slot + 1,
                        userid: info.ident.userid as i32,
                        steamid: &steamid,
                        ip: &ip,
                        name: &info.ident.name,
                    },
                );
                net::file_check_command::dispatch_split(
                    &mut cx,
                    player,
                    file,
                    hash.swap_bytes(),
                    &command,
                    |cx, _, _, _, command| {
                        let line = [&*command.raw(), b"\n"].concat();
                        cx.eng.queue_server_command_bytes(&line);
                        queued = true;
                    },
                );
            }
            if stop {
                break;
            }
        }
        if queued {
            cx.eng.server_execute();
        }
    }
}
