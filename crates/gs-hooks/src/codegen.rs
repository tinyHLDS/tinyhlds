//! Reads hooks.toml, lints the owner traits and renders the hook chains.
//!
//! Included by build.rs and by tests/lint.rs with `#[path]`, so it must not
//! depend on anything that only exists in one of them.

use std::collections::BTreeMap;

use quote::ToTokens;
use serde::Deserialize;
use syn::{FnArg, Item, Pat, ReturnType, TraitItem, Type};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Doc {
    #[serde(default)]
    source: Vec<SourceSpec>,
    #[serde(default)]
    hook: Vec<HookSpec>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceSpec {
    owner: String,
    file: String,
    /// `[name, type]` of the context parameter that follows `&mut self`, for
    /// example `["eng", "&mut dyn crate::surface::EngineApi"]`. It is not a hook
    /// argument: every handler and the original receive it.
    #[serde(default)]
    context: Option<Vec<String>>,
    /// The host's state holds both the engine and the chains, so the hook module gets
    /// `dispatch_split` (see `NetState`).
    #[serde(default)]
    split: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HookSpec {
    owner: String,
    method: String,
    #[serde(default)]
    args: Vec<(String, String)>,
    /// Arguments a pre handler cannot change: its edit is undone, and `hl.set_arg`
    /// refuses it. For an argument the original takes from somewhere else too.
    #[serde(default)]
    fixed: Vec<String>,
    #[serde(default = "unit")]
    ret: String,
}

fn unit() -> String {
    "()".to_string()
}

/// One trait method as declared in a source file. Types are normalised by
/// `syn`'s printer, so `&str` and `& str` compare equal.
#[derive(Clone, Debug, PartialEq)]
struct Sig {
    args: Vec<(String, String)>,
    ret: String,
    /// From hooks.toml; empty for a trait method.
    fixed: Vec<String>,
    /// From the [[source]]; false for a trait method.
    split: bool,
}

/// The generated Rust source and every file it was built from.
pub struct Output {
    pub code: String,
    pub sources: Vec<String>,
}

fn print_type(src: &str) -> Result<String, String> {
    let ty: Type = syn::parse_str(src).map_err(|e| format!("bad type `{src}`: {e}"))?;
    Ok(ty.to_token_stream().to_string())
}

fn snake(owner: &str) -> String {
    let mut out = String::new();
    for (i, c) in owner.chars().enumerate() {
        if c.is_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// Parses `hooks_toml`, lints every source trait and renders the chains.
/// `read` returns the text of a repo-relative source path.
pub fn generate(
    hooks_toml: &str,
    read: &dyn Fn(&str) -> Result<String, String>,
) -> Result<Output, String> {
    let doc: Doc = toml::from_str(hooks_toml).map_err(|e| format!("hooks.toml: {e}"))?;
    let mut errors: Vec<String> = Vec::new();

    // owner -> (file, method -> signature, context as (name, printed type))
    type Owner = (String, BTreeMap<String, Sig>, Option<(String, String)>);
    let mut traits: BTreeMap<String, Owner> = BTreeMap::new();
    let mut sources = Vec::new();
    for s in &doc.source {
        if traits.contains_key(&s.owner) {
            return Err(format!(
                "hooks.toml: owner `{}` has two [[source]] entries",
                s.owner
            ));
        }
        let ctx = match s.context.as_deref() {
            None => None,
            Some([name, ty]) => Some((
                name.clone(),
                print_type(ty).map_err(|e| format!("hooks.toml [[source]] {}: {e}", s.owner))?,
            )),
            Some(_) => {
                return Err(format!(
                    "hooks.toml [[source]] {}: context must be [name, type]",
                    s.owner
                ))
            }
        };
        let text = read(&s.file)?;
        sources.push(s.file.clone());
        let file = syn::parse_file(&text).map_err(|e| format!("{}: {e}", s.file))?;
        let Some(item) = file.items.iter().find_map(|it| match it {
            Item::Trait(t) if t.ident == s.owner => Some(t),
            _ => None,
        }) else {
            return Err(format!("{}: no `trait {}` to lint", s.file, s.owner));
        };
        let mut methods = BTreeMap::new();
        for ti in &item.items {
            let TraitItem::Fn(f) = ti else { continue };
            let name = f.sig.ident.to_string();
            let here = format!("{}::{name} in {}", s.owner, s.file);
            let mut inputs = f.sig.inputs.iter();
            match inputs.next() {
                Some(FnArg::Receiver(r)) if r.reference.is_some() && r.mutability.is_some() => {}
                _ => {
                    errors.push(format!(
                        "{here} must take `&mut self` (hooks of other calls are not made)"
                    ));
                    continue;
                }
            }
            if let Some((cname, cty)) = &ctx {
                let ok = match inputs.next() {
                    Some(FnArg::Typed(pt)) => {
                        matches!(&*pt.pat, Pat::Ident(pi) if pi.ident == cname.as_str())
                            && pt.ty.to_token_stream().to_string() == *cty
                    }
                    _ => false,
                };
                if !ok {
                    errors.push(format!(
                        "{here} must take `{cname}: {}` right after `&mut self`",
                        pretty(cty)
                    ));
                    continue;
                }
            }
            let mut args = Vec::new();
            for arg in inputs {
                let FnArg::Typed(pt) = arg else { continue };
                let Pat::Ident(pi) = &*pt.pat else {
                    errors.push(format!("{here}: parameters must be plain names"));
                    continue;
                };
                args.push((pi.ident.to_string(), pt.ty.to_token_stream().to_string()));
            }
            let ret = match &f.sig.output {
                ReturnType::Default => "()".to_string(),
                ReturnType::Type(_, t) => t.to_token_stream().to_string(),
            };
            let fixed = Vec::new();
            methods.insert(
                name,
                Sig {
                    args,
                    ret,
                    fixed,
                    split: false,
                },
            );
        }
        traits.insert(s.owner.clone(), (s.file.clone(), methods, ctx));
    }

    // Every hook must name a real method with the same signature.
    let mut seen: BTreeMap<(String, String), ()> = BTreeMap::new();
    let mut hooks = Vec::new();
    for h in &doc.hook {
        let key = (h.owner.clone(), h.method.clone());
        let here = format!("hooks.toml [[hook]] {}::{}", h.owner, h.method);
        if seen.insert(key, ()).is_some() {
            errors.push(format!("{here} is listed twice"));
            continue;
        }
        let Some((file, methods, ctx)) = traits.get(&h.owner) else {
            errors.push(format!("{here}: owner `{}` has no [[source]]", h.owner));
            continue;
        };
        let Some(want) = methods.get(&h.method) else {
            errors.push(format!("{here} names no method in {file}"));
            continue;
        };
        let mut args = Vec::new();
        for (n, t) in &h.args {
            match print_type(t) {
                Ok(t) => args.push((n.clone(), t)),
                Err(e) => errors.push(format!("{here}: {e}")),
            }
        }
        let ret = match print_type(&h.ret) {
            Ok(r) => r,
            Err(e) => {
                errors.push(format!("{here}: {e}"));
                continue;
            }
        };
        let got = Sig {
            args: args.clone(),
            ret: ret.clone(),
            fixed: Vec::new(),
            split: false,
        };
        if &got != want {
            errors.push(format!(
                "{here} does not match {file}: hooks.toml has args {:?} ret {}, the trait has args {:?} ret {}",
                got.args, got.ret, want.args, want.ret
            ));
            continue;
        }
        if let Some(n) = h
            .fixed
            .iter()
            .find(|n| !h.args.iter().any(|(a, _)| a == *n))
        {
            errors.push(format!("{here}: fixed names no argument `{n}`"));
            continue;
        }
        let mut sig = want.clone();
        sig.fixed.clone_from(&h.fixed);
        sig.split = doc.source.iter().any(|s| s.owner == h.owner && s.split);
        hooks.push((h.owner.clone(), h.method.clone(), sig, ctx.clone()));
    }

    // Every trait method needs a hook.
    for (owner, (file, methods, _)) in &traits {
        for (name, sig) in methods {
            if seen.contains_key(&(owner.clone(), name.clone())) {
                continue;
            }
            let args: Vec<String> = sig
                .args
                .iter()
                .map(|(n, t)| format!("[\"{n}\", \"{}\"]", pretty(t)))
                .collect();
            errors.push(format!(
                "{owner}::{name} in {file} has no hooks.toml entry. Add:\n\n[[hook]]\nowner = \"{owner}\"\nmethod = \"{name}\"\nargs = [{}]\nret = \"{}\"\n",
                args.join(", "),
                pretty(&sig.ret)
            ));
        }
    }

    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }
    Ok(Output {
        code: render(&hooks),
        sources,
    })
}

type Hook = (String, String, Sig, Option<(String, String)>);

fn render(hooks: &[Hook]) -> String {
    let mut by_owner: BTreeMap<String, Vec<&Hook>> = BTreeMap::new();
    for h in hooks {
        by_owner.entry(snake(&h.0)).or_default().push(h);
    }
    let mut out =
        String::from("// @generated by crates/gs-hooks/build.rs from hooks.toml. Do not edit.\n\n");
    for (owner, list) in &by_owner {
        out.push_str(&format!(
            "/// Hook chains for the `{owner}` owner.\npub mod {owner} {{\n"
        ));
        for (o, m, sig, ctx) in list {
            render_hook(&mut out, o, m, sig, ctx.as_ref());
        }
        // Owners with a context are the game's: their chains are held together and
        // bound for plugins.
        let list: Vec<&Hook> = list
            .iter()
            .copied()
            .filter(|h| {
                h.3.is_some() && !(h.0 == "GameDll" && UNDISPATCHED.contains(&h.1.as_str()))
            })
            .collect();
        if !list.is_empty() {
            render_set(&mut out, &list);
        }
        out.push_str("}\n\n");
        if !list.is_empty() {
            render_macros(&mut out, owner, &list);
        }
    }
    out
}

/// `GameDll` methods the engine calls without a chain: they get no chain in `Hooks` and
/// no plugin binding, so a handler cannot be registered that would never run.
/// - `game_init`: the host runs GameDLLInit before it loads the plugins.
/// - `run_action`: runs what a plugin queued; what it does runs the game's own chains.
/// - `next_player_move`: no call of the original engine, but our split of StartFrame. The command
///   it gives runs through the same chains as a player's.
const UNDISPATCHED: [&str; 3] = ["game_init", "next_player_move", "run_action"];

/// Argument and result types a script can take and give.
const PLAIN: [&str; 18] = [
    "()",
    "&str",
    "&[u8]",
    "Option<&str>",
    "Option<&[u8]>",
    "String",
    "[f32; 3]",
    "Option<String>",
    "Option<std::sync::Arc<str>>",
    "Option<u16>",
    "Option<[f32; 3]>",
    "bool",
    "u8",
    "u16",
    "u32",
    "i32",
    "f32",
    "usize",
];

fn render_set(out: &mut String, list: &[&Hook]) {
    let each = |line: &str| -> String {
        list.iter()
            .map(|h| line.replace("@M@", &h.1))
            .collect::<String>()
    };
    out.push_str("    /// One chain for each hook of this owner that is dispatched.\n");
    out.push_str("    pub struct Hooks<C> {\n");
    out.push_str(&each("        pub @M@: @M@::Chain<C>,\n"));
    out.push_str("    }\n\n    impl<C> Default for Hooks<C> {\n        fn default() -> Self {\n            Self {\n");
    out.push_str(&each("                @M@: Default::default(),\n"));
    out.push_str("            }\n        }\n    }\n");
}

/// `<owner>_hooks!(m)` calls `m!` with one `{field pre post Args Ret}` group per hook.
/// `<owner>_lua_hooks!(m)` calls it with `{field "on_x" "on_post_x" [args]}` groups for
/// the hooks whose types are all plain values.
fn render_macros(out: &mut String, owner: &str, list: &[&Hook]) {
    let mut all = String::new();
    let mut lua = String::new();
    for (_, m, sig, _) in list {
        let lt = if sig.args.iter().any(|(_, t)| t.contains('&')) {
            "<'_>"
        } else {
            ""
        };
        let ret = pretty(&sig.ret).replace("crate ::", "$crate::");
        all.push_str(&format!(
            "            {{ {m} pre_{m} post_{m} ($crate::{owner}::{m}::Args{lt}) ({ret}) }}\n"
        ));
        // The spaces of the printed tokens differ from those of the list.
        let bare = |t: &str| t.replace(' ', "");
        let plain = |t: &str| PLAIN.iter().any(|p| bare(p) == bare(t));
        if plain(&sig.ret) && sig.args.iter().all(|(_, t)| plain(t)) {
            let names: Vec<&str> = sig.args.iter().map(|(n, _)| n.as_str()).collect();
            lua.push_str(&format!(
                "            {{ {m} pre_{m} post_{m} \"on_{m}\" \"on_post_{m}\" [{}] [{}] }}\n",
                names.join(" "),
                sig.fixed.join(" ")
            ));
        }
    }
    for (name, body) in [("hooks", all), ("lua_hooks", lua)] {
        out.push_str(&format!(
            "/// The `{owner}` hooks, for code generated per hook.\n#[macro_export]\nmacro_rules! {owner}_{name} {{\n    ($m:ident) => {{\n        $m! {{\n{body}        }}\n    }};\n}}\n\n"
        ));
    }
}

/// `ctx` is the owner's context parameter, `(name, type)`, when it has one. It
/// is the first parameter after `cx`, and every handler and the original get it.
fn render_hook(
    out: &mut String,
    owner: &str,
    method: &str,
    sig: &Sig,
    ctx: Option<&(String, String)>,
) {
    let ret = &sig.ret;
    // A void method has no `-> ()`, which clippy reports as unneeded.
    let sig_ret = if ret == "()" {
        String::new()
    } else {
        format!(" -> {ret}")
    };
    // A borrowed argument makes `Args` carry a lifetime: `&str` -> `&'a str`.
    let has_ref = sig.args.iter().any(|(_, t)| t.contains('&'));
    let (struct_lt, args_ty) = if has_ref {
        ("<'a>", "Args<'_>")
    } else {
        ("", "Args")
    };
    let field_ty = |t: &str| {
        if has_ref {
            pretty(t).replace('&', "&'a ")
        } else {
            pretty(t)
        }
    };
    let fields: String = sig
        .args
        .iter()
        .map(|(n, t)| format!("            pub {n}: {},\n", field_ty(t)))
        .collect();
    let names: Vec<&str> = sig.args.iter().map(|(n, _)| n.as_str()).collect();
    // The context is the first argument of every call: `(name, type)` for the
    // parameter list, the type for `FnOnce`, and `&mut *name` for each call.
    let (ctx_formal, ctx_ty, ctx_pass) = match ctx {
        Some((name, ty)) => (
            format!(", {name}: {}", pretty(ty)),
            format!(", {}", pretty(ty)),
            format!(", &mut *{name}"),
        ),
        None => (String::new(), String::new(), String::new()),
    };
    let formal = format!(
        "{ctx_formal}{}",
        sig.args
            .iter()
            .map(|(n, t)| format!(", {n}: {}", pretty(t)))
            .collect::<String>()
    );
    let tys = format!(
        "{ctx_ty}{}",
        sig.args
            .iter()
            .map(|(_, t)| format!(", {}", pretty(t)))
            .collect::<String>()
    );
    let call = format!(
        "{ctx_pass}{}",
        names.iter().map(|n| format!(", {n}")).collect::<String>()
    );
    let read = format!(
        "{ctx_pass}{}",
        names
            .iter()
            .map(|n| format!(", args.{n}"))
            .collect::<String>()
    );
    let short = names.join(", ");
    let restore: String = sig
        .fixed
        .iter()
        .map(|n| format!("args.{n} = {n}; "))
        .collect();

    let body = r#"    /// `@OWNER@::@METHOD@`, generated from hooks.toml.
    pub mod @METHOD@ {
        use crate::{HookId, Priority, Slots, Status};

        /// The arguments of one call. A pre handler may edit them: later pre
        /// handlers, the original and the post handlers see the edited values.
        #[derive(Clone, Copy)]
        pub struct Args@STRUCT_LT@ {
@FIELDS@        }

        /// A pre handler as stored in the chain.
        pub type Pre<C> = Box<dyn Fn(&mut C@CTXH@, &mut @ARGS_TY@) -> Status<@RET@> + Send>;
        /// A post handler as stored in the chain.
        pub type Post<C> = Box<dyn Fn(&mut C@CTXH@, &@ARGS_TY@, &@RET@) -> Status<@RET@> + Send>;

        /// Pre and post handlers around the original call. See the crate docs.
        pub struct Chain<C> {
            pre: Slots<Pre<C>>,
            post: Slots<Post<C>>,
            // Handlers in `pre` and `post` together. `dispatch` tests only this
            // field, so the empty path is one load and one branch.
            handlers: usize,
            // The handlers that act for some players only, with those players as bits.
            limited: Vec<(HookId, u32)>,
            // Set while `dispatch_split` runs the handlers.
            #[allow(dead_code)]
            busy: std::cell::Cell<bool>,
        }

        impl<C> Default for Chain<C> {
            fn default() -> Self {
                Self { pre: Slots::new(), post: Slots::new(), handlers: 0, limited: Vec::new(), busy: Default::default() }
            }
        }

        // Compile-time check: the handlers are `Send`, so a chain moves to the
        // sim thread with its host state. This stops building if that breaks.
        const _: () = {
            #[allow(dead_code)]
            fn is_send<T: Send>() {}
            #[allow(dead_code)]
            fn chain_is_send<C: Send>() {
                is_send::<Chain<C>>();
            }
        };

        impl<C> Chain<C> {
            /// True when no handler is registered; `dispatch` then calls the
            /// original and nothing else.
            #[inline]
            pub fn is_empty(&self) -> bool {
                self.handlers == 0
            }

            /// Says that the handler `id` acts only for the players in `players` (bit 0 is
            /// player 1), so that a caller of [`Self::wants`] can skip the others.
            pub fn limit(&mut self, id: HookId, players: u32) {
                self.limited.push((id, players));
            }

            /// True when some handler may act for `player`.
            pub fn wants(&self, player: u16) -> bool {
                let bit = 1u32.checked_shl(u32::from(player).wrapping_sub(1)).unwrap_or(0);
                self.handlers > self.limited.len()
                    || self.limited.iter().any(|&(_, players)| players & bit != 0)
            }

            /// Adds a pre handler. Higher `priority` runs first; equal
            /// priorities run in registration order.
            pub fn on_pre(
                &mut self,
                priority: Priority,
                handler: impl Fn(&mut C@CTXH@, &mut @ARGS_TY@) -> Status<@RET@> + Send + 'static,
            ) -> HookId {
                self.handlers += 1;
                self.pre.insert(priority, Box::new(handler))
            }

            /// `on_pre` with an id from `HookId::reserve`, for a handler that is added
            /// later than its id is needed.
            pub fn on_pre_as(
                &mut self,
                id: HookId,
                priority: Priority,
                handler: impl Fn(&mut C@CTXH@, &mut @ARGS_TY@) -> Status<@RET@> + Send + 'static,
            ) {
                self.handlers += 1;
                self.pre.insert_as(id, priority, Box::new(handler));
            }

            /// Adds a post handler. It sees the args the original got and the
            /// value so far, and may replace the value.
            pub fn on_post(
                &mut self,
                priority: Priority,
                handler: impl Fn(&mut C@CTXH@, &@ARGS_TY@, &@RET@) -> Status<@RET@> + Send + 'static,
            ) -> HookId {
                self.handlers += 1;
                self.post.insert(priority, Box::new(handler))
            }

            /// `on_post` with an id from `HookId::reserve`, for a handler that is added
            /// later than its id is needed.
            pub fn on_post_as(
                &mut self,
                id: HookId,
                priority: Priority,
                handler: impl Fn(&mut C@CTXH@, &@ARGS_TY@, &@RET@) -> Status<@RET@> + Send + 'static,
            ) {
                self.handlers += 1;
                self.post.insert_as(id, priority, Box::new(handler));
            }

            /// Removes a handler registered with `on_pre` or `on_post`.
            pub fn remove(&mut self, id: HookId) -> bool {
                let removed = self.pre.remove(id) || self.post.remove(id);
                self.handlers -= usize::from(removed);
                self.limited.retain(|&(limited, _)| limited != id);
                removed
            }

            /// Runs the chain around `orig`. With no handler it is `orig` after
            /// one branch: no `Args` is built.
            #[inline(always)]
            #[allow(clippy::let_unit_value, clippy::too_many_arguments)]
            pub fn dispatch<O>(&self, cx: &mut C@FORMAL@, orig: O)@SIG_RET@
            where
                O: FnOnce(&mut C@TYS@)@SIG_RET@,
            {
                if self.is_empty() {
                    return orig(cx@CALL@);
                }
                // One pre handler and nothing after: no loop, no merge.
                if let (Some(h), true) = (self.pre.single(), self.post.is_empty()) {
                    let mut args = Args { @SHORT@ };
                    let status = h(cx@CTXP@, &mut args);
                    crate::ended::forget();
                    @RESTORE@
                    return match status {
                        Status::Supercede(v) => v,
                        Status::Override(v) => {
                            let _ = orig(cx@READ@);
                            v
                        }
                        _ => orig(cx@READ@),
                    };
                }
                self.run(cx@CALL@, orig)
            }

            #[inline(never)]
            #[allow(clippy::let_unit_value, clippy::too_many_arguments)]
            fn run<O>(&self, cx: &mut C@FORMAL@, orig: O)@SIG_RET@
            where
                O: FnOnce(&mut C@TYS@)@SIG_RET@,
            {
                let mut args = Args { @SHORT@ };
                let mut verdict: Status<@RET@> = Status::Ignored;
                for h in self.pre.iter() {
                    let s = h(cx@CTXP@, &mut args);
                    @RESTORE@
                    if s.rank() >= verdict.rank() {
                        verdict = s;
                    }
                }
                crate::ended::forget();
                let mut ret = match verdict {
                    Status::Supercede(v) => v,
                    Status::Override(v) => {
                        let _ = orig(cx@READ@);
                        v
                    }
                    _ => orig(cx@READ@),
                };
                for h in self.post.iter() {
                    h(cx@CTXP@, &args, &ret).apply(&mut ret);
                }
                crate::ended::forget();
                ret
            }
        }
@SPLIT@    }

"#;
    let split = if sig.split { SPLIT } else { "" };
    let body = body.replace("@SPLIT@", split);
    let plain_formal: String = sig
        .args
        .iter()
        .map(|(n, t)| format!(", {n}: {}", pretty(t)))
        .collect();
    let plain_tys: String = sig
        .args
        .iter()
        .map(|(_, t)| format!(", {}", pretty(t)))
        .collect();
    let plain_call: String = names.iter().map(|n| format!(", {n}")).collect();
    let plain_read: String = names.iter().map(|n| format!(", args.{n}")).collect();
    let body = body
        .replace("@PFORMAL@", &plain_formal)
        .replace("@PTYS@", &plain_tys)
        .replace("@PCALL@", &plain_call)
        .replace("@PREAD@", &plain_read)
        .replace("@OWNER@", owner)
        .replace("@METHOD@", method)
        .replace("@STRUCT_LT@", struct_lt)
        .replace("@FIELDS@", &fields)
        .replace("@ARGS_TY@", args_ty)
        .replace("@RET@", ret)
        .replace("@FORMAL@", &formal)
        .replace("@TYS@", &tys)
        .replace("@SIG_RET@", &sig_ret)
        .replace("@CALL@", &call)
        .replace("@READ@", &read)
        .replace("@SHORT@", &short)
        .replace("@RESTORE@", &restore)
        .replace("@CTXH@", &ctx_ty)
        .replace("@CTXP@", &ctx_pass);
    out.push_str(&body);
}

/// `dispatch` for a host whose one state holds both the engine and the chains: the engine is
/// borrowed for the handlers only, so the original gets the whole state back.
const SPLIT: &str = r#"
        /// Runs this hook's chain of `state` around `orig`. With no handler it is `orig`
        /// after one branch. While a handler runs, the chain runs no second time: the
        /// action that the handler calls gets the original.
        #[inline(always)]
        #[allow(clippy::let_unit_value, clippy::too_many_arguments)]
        pub fn dispatch_split<S, O>(state: &mut S@PFORMAL@, orig: O)@SIG_RET@
        where
            S: crate::NetState,
            O: FnOnce(&mut S@PTYS@)@SIG_RET@,
        {
            let chain = &state.net_hooks().@METHOD@;
            if chain.is_empty() || chain.busy.get() {
                return orig(state@PCALL@);
            }
            let mut args = Args { @SHORT@ };
            let mut verdict: Status<@RET@> = Status::Ignored;
            state.net_engine(&mut |hooks, eng| {
                let _running = crate::Running::enter(&hooks.@METHOD@.busy);
                for h in hooks.@METHOD@.pre.iter() {
                    let s = h(&mut (), eng, &mut args);
                    @RESTORE@
                    if s.rank() >= verdict.rank() {
                        verdict = s;
                    }
                }
                crate::ended::forget();
            });
            let mut ret = match std::mem::replace(&mut verdict, Status::Ignored) {
                Status::Supercede(v) => v,
                Status::Override(v) => {
                    let _ = orig(state@PREAD@);
                    v
                }
                _ => orig(state@PREAD@),
            };
            state.net_engine(&mut |hooks, eng| {
                let _running = crate::Running::enter(&hooks.@METHOD@.busy);
                for h in hooks.@METHOD@.post.iter() {
                    h(&mut (), eng, &args, &ret).apply(&mut ret);
                }
                crate::ended::forget();
            });
            ret
        }
"#;

/// Turns the printer's `& mut Foo` into the `&mut Foo` the author writes.
fn pretty(t: &str) -> String {
    t.replace("& mut ", "&mut ")
        .replace("& ", "&")
        .replace(" < ", "<")
        .replace(" >", ">")
}

#[cfg(test)]
mod tests {
    use super::snake;

    #[test]
    fn owner_names_become_modules() {
        assert_eq!(snake("Engine"), "engine");
        assert_eq!(snake("GameDll"), "game_dll");
    }
}
