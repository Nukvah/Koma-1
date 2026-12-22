//! The account page, user management (the admin's), library settings and
//! what an account keeps: the requests that write accounts.db. None of
//! them touch the catalogue or `/library`; a library setting is queued
//! for the worker.

use axum::Extension;
use axum::extract::{RawQuery, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};

use serde_json::json;

use maud::html;

use crate::accounts::{Role, SettingChange};
use crate::auth::{Viewer, admin_only, field, form, see_other};
use crate::libraries::{Direction, Kind, Library, colour};
use crate::serve::{AppState, Failure, query_value};
use crate::ui::admin::{Ask, Choice, LibraryRow, TakeoutRow, UserRow};
use crate::ui::settings::{Counts, Frame, Here};
use crate::{b64, kept, password};

/// Every library (with the settings changed in the UI); none before the
/// first scan.
async fn all_libraries(state: &AppState) -> Result<Vec<Library>, Failure> {
    match state
        .query(|c| Ok(Library::all(c.library_keys()?, &c.library_settings()?)))
        .await
    {
        Err(Failure::NotScanned) => Ok(Vec::new()),
        other => other,
    }
}

fn visible(all: &[Library], me: &Viewer) -> Vec<Library> {
    all.iter()
        .filter(|l| l.visible_to(me.id))
        .cloned()
        .collect()
}

// The settings shell.

/// The menu's counts for `me`.
pub(crate) async fn counts(
    state: &AppState,
    me: &Viewer,
    all: &[Library],
) -> Result<Counts, Failure> {
    let libraries = all
        .iter()
        .filter(|l| l.visible_to(me.id) && may_edit(me, l))
        .count();
    let accounts = if me.is_admin() {
        state.accounts(|a| Ok(a.count()?)).await? as usize
    } else {
        0
    };
    let (jobs, trash) = if me.role >= Role::User {
        (
            crate::curate::going(state, me).await?,
            crate::curate::trash_count(state, me).await?,
        )
    } else {
        (0, 0)
    };
    Ok(Counts {
        libraries,
        accounts,
        jobs,
        trash,
    })
}

/// A settings page for `me`: the menu's counts, the libraries for the
/// quick search panel, and the page's own part.
pub(crate) async fn settings_page(
    state: &AppState,
    me: &Viewer,
    here: Here,
    head: maud::Markup,
    main: maud::Markup,
) -> Result<String, Failure> {
    let all = all_libraries(state).await?;
    settings_page_with(state, me, &all, here, head, main).await
}

/// [`settings_page`] with the libraries read already.
pub(crate) async fn settings_page_with(
    state: &AppState,
    me: &Viewer,
    all: &[Library],
    here: Here,
    head: maud::Markup,
    main: maud::Markup,
) -> Result<String, Failure> {
    let counts = counts(state, me, all).await?;
    let libraries = visible(all, me);
    Ok(crate::ui::settings::page(Frame {
        me,
        here,
        counts: &counts,
        libraries: &libraries,
        head,
        main,
    }))
}

/// `GET /settings`: the menu (a phone's page; a list on a larger screen).
pub async fn menu_page(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
) -> Result<Html<String>, Failure> {
    let all = all_libraries(&state).await?;
    let counts = counts(&state, &me, &all).await?;
    let main = crate::ui::settings::menu(&me, &counts);
    Ok(Html(
        settings_page_with(&state, &me, &all, Here::Menu, html! {}, main).await?,
    ))
}

// The account page.

/// `GET /account`; `?done=` says what was just done.
pub async fn account_page(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    RawQuery(q): RawQuery,
) -> Result<Response, Failure> {
    let note = match query_value(q.as_deref(), "done").as_deref() {
        Some("password") => Some("Password changed. Your other devices are signed out."),
        Some("signout") => Some("Signed out there."),
        Some("others") => Some("Signed out everywhere else."),
        Some("passkey") => Some("Passkeys updated."),
        _ => None,
    };
    account_with(&state, &me, note, None, StatusCode::OK).await
}

async fn account_with(
    state: &AppState,
    me: &Viewer,
    note: Option<&str>,
    error: Option<&str>,
    status: StatusCode,
) -> Result<Response, Failure> {
    let all = all_libraries(state).await?;
    let id = me.id;
    let (account, sessions, passkeys, reading, series_settings) = state
        .accounts(move |a| {
            let account = a.by_id(id)?.ok_or(Failure::NotFound)?;
            Ok((
                account,
                a.sessions(id)?,
                a.passkeys(id)?,
                a.reading(id)?,
                a.kept_series(id)?,
            ))
        })
        .await?;
    // A book is finished at its last page (or chapter).
    let ids: Vec<i64> = reading.iter().map(|r| r.0).collect();
    let lengths = match state.query(move |c| Ok(c.books_brief(&ids)?)).await {
        Err(Failure::NotScanned) => Vec::new(),
        other => other?,
    };
    let finished = reading
        .iter()
        .filter(|(book, _, at, _)| {
            lengths
                .iter()
                .any(|(b, _, pages, _)| b == book && *pages > 0 && at >= pages)
        })
        .count() as i64;
    let takeout = !takeout_choices(state, me, &all).await?.is_empty();
    let notice = crate::serve::guest_notice(state, me).await?;
    let main = crate::ui::settings::account(&crate::ui::settings::AccountPage {
        account: &account,
        sessions: &sessions,
        current: me.session,
        passkeys: &passkeys,
        started: reading.len() as i64,
        finished,
        series_settings,
        takeout,
        notice,
        done: note,
        error,
    });
    let head = html! { script defer src=(crate::ui::assets::account_js_url()) {} };
    let html = settings_page_with(state, me, &all, Here::Account, head, main).await?;
    Ok((status, Html(html)).into_response())
}

// Appearance and Reading.

/// `GET /appearance`.
pub async fn appearance_page(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
) -> Result<Html<String>, Failure> {
    let main = crate::ui::settings::appearance(&me);
    Ok(Html(
        settings_page(&state, &me, Here::Appearance, html! {}, main).await?,
    ))
}

/// The EPUB reader's keys, kept for every EPUB.
const EPUB_KEYS: [&str; 6] = ["esize", "ewidth", "espace", "efont", "epage", "ejustify"];

/// `GET /reading[?done=saved|reset]`.
pub async fn reading_page(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    RawQuery(q): RawQuery,
) -> Result<Html<String>, Failure> {
    use crate::ui::reader::{Background, Fit, Mode};
    let id = me.id;
    let (defaults, text, series) = state
        .accounts(move |a| {
            let defaults = a.kept(id, &crate::kept::DEFAULTS.map(str::to_owned))?;
            let text = a.kept(id, &EPUB_KEYS.map(str::to_owned))?;
            Ok((defaults, text, a.series_settings(id)?))
        })
        .await?;
    let ids: Vec<i64> = series.iter().map(|s| s.series).collect();
    let viewer = me.clone();
    let about = match state
        .query(move |c| {
            let mut out = Vec::with_capacity(ids.len());
            for id in ids {
                let found = match c.series_by_id(id)? {
                    Some(s) if viewer.sees(&s.path) => {
                        let cover = match c.first_book(id)? {
                            Some(b) => c.book_cover(b)?,
                            None => None,
                        };
                        Some((s.name, cover))
                    }
                    _ => None,
                };
                out.push(found);
            }
            Ok(out)
        })
        .await
    {
        Err(Failure::NotScanned) => vec![None; series.len()],
        other => other?,
    };
    let rows: Vec<_> = series.into_iter().zip(about).collect();
    let get = |k: &str| {
        defaults
            .iter()
            .find(|(x, _)| x == k)
            .map(|(_, v)| v.as_str())
    };
    let done = match query_value(q.as_deref(), "done").as_deref() {
        Some("saved") => Some("Saved: every series without settings of its own starts so."),
        Some("reset") => Some("Reset: those series start as every series does."),
        Some("epub") => Some("The EPUB settings are back to the defaults."),
        _ => None,
    };
    let main = crate::ui::settings::reading(&crate::ui::settings::ReadingPage {
        mode: get("mode").and_then(Mode::parse).unwrap_or(Mode::Auto),
        fit: get("fit").and_then(Fit::parse).unwrap_or(Fit::Page),
        background: get("bg")
            .and_then(Background::parse)
            .unwrap_or(Background::Black),
        text: crate::ui::epub::Text::of(&text),
        text_kept: !text.is_empty(),
        series: &rows,
        done,
    });
    Ok(Html(
        settings_page(&state, &me, Here::Reading, html! {}, main).await?,
    ))
}

/// `POST /reading`: mode, fit, bg: where every series without settings of
/// its own starts.
pub async fn reading_save(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    body: axum::body::Bytes,
) -> Result<Response, Failure> {
    use crate::ui::reader::{Background, Fit, Mode};
    let f = form(&body);
    let mut pairs = Vec::new();
    if let Some(m) = Mode::parse(field(&f, "mode")) {
        pairs.push(("mode".to_owned(), m.name().to_owned()));
    }
    if let Some(x) = Fit::parse(field(&f, "fit")) {
        pairs.push(("fit".to_owned(), x.name().to_owned()));
    }
    if let Some(b) = Background::parse(field(&f, "bg")) {
        pairs.push(("bg".to_owned(), b.name().to_owned()));
    }
    let id = me.id;
    state
        .accounts(move |a| Ok(a.keep(id, &pairs, false)?))
        .await?;
    Ok(see_other("/reading?done=saved"))
}

/// `POST /reading/reset`: `s` is a series' id, `all` (every series' own
/// settings) or `epub` (the EPUB text settings).
pub async fn reading_reset(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    body: axum::body::Bytes,
) -> Result<Response, Failure> {
    let f = form(&body);
    let which = field(&f, "s").to_owned();
    let id = me.id;
    let done = state
        .accounts(move |a| {
            Ok(match which.as_str() {
                "epub" => {
                    a.unkeep(id, &EPUB_KEYS.map(str::to_owned))?;
                    "epub"
                }
                "all" => {
                    a.forget_series_settings(id, None)?;
                    "reset"
                }
                n => {
                    let series = n.parse::<i64>().map_err(|_| Failure::NotFound)?;
                    a.forget_series_settings(id, Some(series))?;
                    "reset"
                }
            })
        })
        .await?;
    Ok(see_other(&format!("/reading?done={done}")))
}

/// `POST /account/password`: current, password, again.
pub async fn account_password(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    body: axum::body::Bytes,
) -> Result<Response, Failure> {
    let f = form(&body);
    let (current, new) = (
        field(&f, "current").to_owned(),
        field(&f, "password").to_owned(),
    );
    if let Err(e) = password::check_new(&new, field(&f, "again")) {
        return account_with(&state, &me, None, Some(e), StatusCode::BAD_REQUEST).await;
    }
    let (id, session) = (me.id, me.session);
    let turn = crate::serve::password_turn().await?;
    let ok = state
        .accounts(move |a| {
            let account = a.by_id(id)?.ok_or(Failure::NotFound)?;
            if !account
                .password
                .as_deref()
                .is_some_and(|p| password::verify(&current, p, &turn))
            {
                return Ok(false);
            }
            a.set_password(id, &password::hash(&new, &turn), session.as_ref())?;
            Ok(true)
        })
        .await?;
    if ok {
        Ok(see_other("/account?done=password"))
    } else {
        account_with(
            &state,
            &me,
            None,
            Some("Your current password is not that."),
            StatusCode::BAD_REQUEST,
        )
        .await
    }
}

/// `POST /account/signout`: `s` is a session's short id, or `others`.
pub async fn account_signout(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    body: axum::body::Bytes,
) -> Result<Response, Failure> {
    let f = form(&body);
    let which = field(&f, "s").to_owned();
    let (id, mine) = (me.id, me.session);
    let done = state
        .accounts(move |a| {
            if which == "others" {
                if let Some(h) = mine {
                    a.end_other_sessions(id, &h)?;
                }
                return Ok("others");
            }
            for s in a.sessions(id)? {
                if blake3::Hash::from(s.hash).to_hex().starts_with(&which) && which.len() == 16 {
                    a.end_session(id, &s.hash)?;
                }
            }
            Ok("signout")
        })
        .await?;
    Ok(see_other(&format!("/account?done={done}")))
}

/// `POST /account/passkey`: id, do (rename or remove), name.
pub async fn account_passkey(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    body: axum::body::Bytes,
) -> Result<Response, Failure> {
    let f = form(&body);
    let id = b64::decode(field(&f, "id")).ok_or(Failure::NotFound)?;
    let action = field(&f, "do").to_owned();
    let name: String = field(&f, "name")
        .chars()
        .filter(|c| !c.is_control())
        .take(40)
        .collect();
    let account = me.id;
    state
        .accounts(move |a| {
            match action.as_str() {
                "remove" => a.remove_passkey(account, &id)?,
                "rename" if !name.trim().is_empty() => {
                    a.rename_passkey(account, &id, name.trim())?
                }
                _ => false,
            };
            Ok(())
        })
        .await?;
    Ok(see_other("/account?done=passkey"))
}

// Users (the admin's).

/// `GET /users`.
pub async fn users_page(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
) -> Result<Response, Failure> {
    users_with(&state, &me, None, None, StatusCode::OK, None).await
}

async fn users_with(
    state: &AppState,
    me: &Viewer,
    made: Option<(String, String)>,
    error: Option<&str>,
    status: StatusCode,
    ask: Option<&Ask>,
) -> Result<Response, Failure> {
    admin_only(me, "manage accounts")?;
    let all = all_libraries(state).await?;
    let rows = state
        .accounts(|a| {
            let mut rows = Vec::new();
            for account in a.all()? {
                rows.push(UserRow {
                    passkeys: a.passkeys(account.id)?.len(),
                    link: a.has_link(account.id)?,
                    libraries: 0,
                    account,
                });
            }
            Ok(rows)
        })
        .await?;
    let mut rows: Vec<UserRow> = rows
        .into_iter()
        .map(|mut r| {
            r.libraries = all
                .iter()
                .filter(|l| l.owner() == Some(r.account.id))
                .count();
            r
        })
        .collect();
    // The admin first, then by name.
    rows.sort_by_key(|r| (r.account.role != Role::Admin, r.account.name.clone()));
    let proxy = state.auth();
    let header = match (&proxy.header, proxy.proxies.is_empty()) {
        (Some(h), false) => Some(h.as_str()),
        _ => None,
    };
    let main = crate::ui::admin::users(&crate::ui::admin::UsersPage {
        me_id: me.id,
        rows: &rows,
        made: made.as_ref().map(|(n, u)| (n.as_str(), u.as_str())),
        ask,
        proxy: header,
        error,
    });
    let html = settings_page_with(state, me, &all, Here::Users, html! {}, main).await?;
    Ok((status, Html(html)).into_response())
}

/// `POST /users/add`: name. Every account after the admin starts as a guest;
/// the admin makes it a user afterwards if it should keep libraries.
pub async fn users_add(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Result<Response, Failure> {
    admin_only(&me, "add accounts")?;
    let f = form(&body);
    let name = crate::accounts::name_of(field(&f, "name"));
    let n = name.clone();
    let made = state
        .accounts(move |a| match a.create(&n, Role::Guest, None) {
            Ok(account) => Ok(Ok(a.new_link(account.id)?)),
            Err(crate::accounts::CreateError::Taken) => Ok(Err("There is already an account of that name.")),
            Err(crate::accounts::CreateError::BadName) => Ok(Err(
                "A name is lower-case letters, digits, “.”, “_” and “-”, at most 32, starting with a letter or digit.",
            )),
            Err(crate::accounts::CreateError::Db(e)) => Err(Failure::Internal(e)),
        })
        .await?;
    match made {
        Ok(token) => {
            crate::log::info("auth: account added", &[("name", &name), ("by", &me.name)]);
            let url = format!(
                "{}/join/{}",
                crate::auth::site(&headers),
                b64::encode(&token)
            );
            users_with(&state, &me, Some((name, url)), None, StatusCode::OK, None).await
        }
        Err(e) => users_with(&state, &me, None, Some(e), StatusCode::BAD_REQUEST, None).await,
    }
}

/// The private libraries of the account `id`: their series, how many
/// libraries, their size, and the trash's keep time in days.
async fn owned(state: &AppState, id: i64) -> Result<(Vec<i64>, usize, u64, i64), Failure> {
    let (series, libraries, size) = state.query(move |c| Ok(c.owned_series(id)?)).await?;
    let days = state.accounts(|a| Ok(a.trash_days()?)).await?;
    Ok((series, libraries, size, days))
}

/// Sends the private libraries `series` of `name` to the trash, as a change
/// of the admin's (they see none of what is in them). Returns the change.
async fn trash_private(
    state: &AppState,
    me: &Viewer,
    name: &str,
    series: &[i64],
    why: &str,
) -> Result<i64, Failure> {
    let title = format!("{name}'s private libraries to the trash: {why}");
    let (op, _) =
        crate::curate::queue(state, me, "trash", json!({ "series": series }), title).await?;
    Ok(op)
}

/// `POST /users/role`: name, role (guest or user), and `confirm=yes` once the
/// admin has seen what making a user a guest takes away. A guest keeps no
/// library: its private ones go to the trash for the keep time, it is told
/// at its next visit, and made a user again in time it gets them back.
pub async fn users_role(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    body: axum::body::Bytes,
) -> Result<Response, Failure> {
    admin_only(&me, "set roles")?;
    let f = form(&body);
    let name = field(&f, "name").to_owned();
    let role = Role::parse(field(&f, "role")).ok_or(Failure::NotFound)?;
    let confirmed = field(&f, "confirm") == "yes";
    let n = name.clone();
    let Some(account) = state.accounts(move |a| Ok(a.by_name(&n)?)).await? else {
        return Ok(see_other("/users"));
    };
    if account.role == role || account.role == Role::Admin {
        return Ok(see_other("/users"));
    }
    match role {
        Role::Guest => {
            let (series, libraries, size, days) = owned(&state, account.id).await?;
            if !series.is_empty() && !confirmed {
                let ask = Ask {
                    guest: true,
                    name: name.clone(),
                    libraries,
                    series: series.len(),
                    size,
                    days,
                };
                return users_with(&state, &me, None, None, StatusCode::OK, Some(&ask)).await;
            }
            let id = account.id;
            state
                .accounts(move |a| Ok(a.set_role(id, Role::Guest)?))
                .await?;
            if !series.is_empty() {
                let op = trash_private(&state, &me, &name, &series, "made a guest").await?;
                let now = crate::accounts::now();
                let d = crate::accounts::Demotion {
                    by: me.name.clone(),
                    at: now,
                    until: (days > 0).then(|| now + days * 86_400),
                    libraries,
                    series: series.len(),
                    size,
                    op,
                };
                state.accounts(move |a| Ok(a.set_demotion(id, &d)?)).await?;
            }
            crate::log::info(
                "auth: made a guest",
                &[
                    ("name", &name),
                    ("by", &me.name),
                    ("series", &series.len().to_string()),
                ],
            );
        }
        Role::User => {
            let id = account.id;
            let demoted = state
                .accounts(move |a| {
                    a.set_role(id, Role::User)?;
                    let d = a.demotion(id)?;
                    a.clear_demotion(id)?;
                    Ok(d)
                })
                .await?;
            // Made a user again: what went to the trash comes back, if the
            // trash still has it.
            if let Some(d) = demoted {
                let title = format!("{name}'s private libraries back from the trash");
                crate::curate::queue(&state, &me, "undo", json!({ "op": d.op }), title).await?;
            }
        }
        Role::Admin => {}
    }
    Ok(see_other("/users"))
}

/// `POST /users/link`: name. A new sign-in link (also to reset a
/// forgotten password).
pub async fn users_link(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Result<Response, Failure> {
    admin_only(&me, "make sign-in links")?;
    let f = form(&body);
    let name = field(&f, "name").to_owned();
    let n = name.clone();
    let token = state
        .accounts(move |a| match a.by_name(&n)? {
            Some(account) if account.role != Role::Admin => Ok(Some(a.new_link(account.id)?)),
            _ => Ok(None),
        })
        .await?
        .ok_or(Failure::NotFound)?;
    let url = format!(
        "{}/join/{}",
        crate::auth::site(&headers),
        b64::encode(&token)
    );
    users_with(&state, &me, Some((name, url)), None, StatusCode::OK, None).await
}

/// `POST /users/remove`: name. Its folder stays on disk.
pub async fn users_remove(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    body: axum::body::Bytes,
) -> Result<Response, Failure> {
    admin_only(&me, "remove accounts")?;
    let f = form(&body);
    let name = field(&f, "name").to_owned();
    let confirmed = field(&f, "confirm") == "yes";
    // Its private libraries go to the trash first, once the admin has seen
    // how many and how big.
    let n = name.clone();
    let removed = state
        .accounts(move |a| Ok(a.by_name(&n)?.filter(|x| x.role != Role::Admin)))
        .await?;
    if let Some(account) = removed {
        let (series, libraries, size, days) = owned(&state, account.id).await?;
        if !series.is_empty() {
            if !confirmed {
                let ask = Ask {
                    guest: false,
                    name: name.clone(),
                    libraries,
                    series: series.len(),
                    size,
                    days,
                };
                return users_with(&state, &me, None, None, StatusCode::OK, Some(&ask)).await;
            }
            trash_private(&state, &me, &name, &series, "account removed").await?;
        }
    }
    let n = name.clone();
    let removed = state
        .accounts(move |a| match a.by_name(&n)? {
            Some(account) => Ok(a.remove(account.id)?),
            None => Ok(false),
        })
        .await?;
    if removed {
        crate::log::info(
            "auth: account removed",
            &[("name", &name), ("by", &me.name)],
        );
    }
    Ok(see_other("/users"))
}

/// `POST /users/handover`: to, password (the admin's own).
pub async fn users_handover(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    body: axum::body::Bytes,
) -> Result<Response, Failure> {
    admin_only(&me, "hand over the admin role")?;
    let f = form(&body);
    let to = field(&f, "to").to_owned();
    let pw = field(&f, "password").to_owned();
    let id = me.id;
    let turn = crate::serve::password_turn().await?;
    let done = state
        .accounts(move |a| {
            let admin = a.by_id(id)?.ok_or(Failure::NotFound)?;
            if !admin
                .password
                .as_deref()
                .is_some_and(|p| password::verify(&pw, p, &turn))
            {
                return Ok(Err("That is not your password."));
            }
            let Some(target) = a.by_name(&to)? else {
                return Ok(Err("There is no such account."));
            };
            Ok(if a.hand_over(id, target.id)? {
                crate::log::info(
                    "auth: admin role handed over",
                    &[("from", &admin.name), ("to", &to)],
                );
                Ok(())
            } else {
                Err("The role could not be handed over.")
            })
        })
        .await?;
    match done {
        Ok(()) => Ok(see_other("/account")),
        Err(e) => users_with(&state, &me, None, Some(e), StatusCode::BAD_REQUEST, None).await,
    }
}

// Library settings.

/// Whether `me` may change `library`'s settings: as for organising it
/// ([`crate::curate::may_organise`]), the admin the shared ones, a user (or
/// the admin) those in their own folder.
fn may_edit(me: &Viewer, library: &Library) -> bool {
    crate::curate::may_organise(me, &library.folder)
}

/// `GET /libraries[?l=<folder>]`: the libraries the account sees, the one
/// asked (else the first it may change) open in the editor.
pub async fn libraries_page(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    RawQuery(q): RawQuery,
) -> Result<Response, Failure> {
    let open = query_value(q.as_deref(), "l");
    let done = match query_value(q.as_deref(), "done").as_deref() {
        Some("removed") => Some("The library is deleted."),
        Some("deleted") => Some(
            "The library is deleted. Its series are in the Trash, where you can restore them; Jobs can undo it all.",
        ),
        _ => None,
    };
    settings_with(&state, &me, open.as_deref(), done, None, StatusCode::OK).await
}

async fn settings_with(
    state: &AppState,
    me: &Viewer,
    open: Option<&str>,
    done: Option<&str>,
    error: Option<&str>,
    status: StatusCode,
) -> Result<Response, Failure> {
    let (all, applied, sizes) = match state
        .query(|c| {
            Ok((
                Library::all(c.library_keys()?, &c.library_settings()?),
                c.settings_applied()?,
                c.library_sizes()?,
            ))
        })
        .await
    {
        Err(Failure::NotScanned) => (Vec::new(), 0, Default::default()),
        other => other?,
    };
    let libraries = visible(&all, me);
    let trash_days = state.accounts(|a| Ok(a.trash_days()?)).await?;
    let queued: Vec<String> = state
        .accounts(move |a| Ok(a.changes_after(applied)?))
        .await?
        .into_iter()
        .map(|c| c.folder)
        .collect();
    let owners = state
        .accounts(|a| Ok(a.all()?))
        .await?
        .into_iter()
        .map(|a| (a.id, a.name))
        .collect::<std::collections::HashMap<i64, String>>();
    let folders: Vec<String> = libraries.iter().map(|l| l.folder.clone()).collect();
    let presets = state
        .accounts(move |a| {
            Ok(folders
                .iter()
                .map(|f| crate::convert::upload_preset(a, f))
                .collect::<Vec<_>>())
        })
        .await?;
    let rows: Vec<LibraryRow> = libraries
        .iter()
        .zip(presets)
        .map(|(l, convert)| LibraryRow {
            convert,
            size: sizes.get(&l.folder).copied().unwrap_or(0),
            editable: may_edit(me, l),
            queued: queued.contains(&l.folder),
            owner: l.owner().and_then(|o| owners.get(&o).cloned()),
            library: l.clone(),
        })
        .collect();
    let main = crate::ui::admin::libraries(&crate::ui::admin::LibrariesPage {
        notice: crate::serve::worker_notice(state, me),
        me_id: me.id,
        admin: me.is_admin(),
        may_make: me.role >= Role::User,
        rows: &rows,
        open,
        done,
        error,
        trash_days,
    });
    let head = html! { script defer src=(crate::ui::assets::account_js_url()) {} };
    let html = settings_page_with(state, me, &all, Here::Libraries, head, main).await?;
    Ok((status, Html(html)).into_response())
}

/// `POST /libraries`: folder, name, kind, dir, colour, screen. Queued; the
/// worker writes it into the catalogue.
pub async fn settings_save(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    body: axum::body::Bytes,
) -> Result<Response, Failure> {
    let f = form(&body);
    let folder = field(&f, "folder").to_owned();
    let all = all_libraries(&state).await?;
    let library = all
        .iter()
        .find(|l| l.folder == folder && l.visible_to(me.id))
        .ok_or(Failure::NotFound)?;
    if !may_edit(&me, library) {
        if library.owner().is_some() {
            return Err(crate::curate::refuse(&me));
        }
        return Err(Failure::Forbidden(format!(
            "Only the admin can change a shared library's settings. You are signed in as {}, a {}.",
            me.name,
            me.role.as_str()
        )));
    }
    let name = field(&f, "name").trim().to_owned();
    // A form from before the setting keeps what the library has.
    let screen = match field(&f, "screen") {
        "" => Some(library.screen),
        s => s
            .parse::<u32>()
            .ok()
            .and_then(crate::copies::Screen::from_edge),
    };
    let change = match (
        Kind::parse(field(&f, "kind")),
        Direction::from_code(field(&f, "dir")),
        colour(field(&f, "colour")),
        screen,
    ) {
        (Some(kind), Some(dir), Some(c), Some(screen))
            if !name.is_empty()
                && name.chars().count() <= 64
                && !name.chars().any(char::is_control) =>
        {
            SettingChange {
                id: 0,
                folder,
                name,
                kind: kind.as_str().to_owned(),
                direction: dir.code().to_owned(),
                colour: c.0.to_owned(),
                screen,
            }
        }
        _ => {
            return settings_with(
                &state,
                &me,
                Some(&library.folder),
                None,
                Some("A name (at most 64 characters), a type, a direction, a colour and a screen copy size, please."),
                StatusCode::BAD_REQUEST,
            )
            .await;
        }
    };
    crate::optimise::set_upload_preset(&state, &change.folder, field(&f, "convert")).await?;
    let id = me.id;
    let back = format!(
        "/libraries?l={}",
        crate::libraries::encode_path_part(&change.folder)
    );
    state
        .accounts(move |a| Ok(a.queue_change(&change, id)?))
        .await?;
    Ok(see_other(&back))
}

// What an account keeps.

/// `POST /kept`: form fields `key=value`, from the readers' scripts
/// (`sendBeacon`). Keys and values are checked ([`kept::allowed`]).
pub async fn kept_save(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    body: axum::body::Bytes,
) -> Result<Response, Failure> {
    let pairs = kept::only_allowed(form(&body));
    if !pairs.is_empty() {
        let id = me.id;
        state
            .accounts(move |a| Ok(a.keep(id, &pairs, false)?))
            .await?;
    }
    Ok(StatusCode::NO_CONTENT.into_response())
}

// Making and removing libraries (M9, wave 2c-2).

/// `GET /libraries/new`: before any library, setup's second step (the
/// admin's); after, the form on `/settings`.
pub async fn new_library_page(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
) -> Result<Response, Failure> {
    if me.role < Role::User {
        return Err(crate::curate::refuse(&me));
    }
    let all = all_libraries(&state).await?;
    if me.is_admin() && all.is_empty() {
        return Ok(Html(crate::ui::gate::first_library(me.role, None, true)).into_response());
    }
    // None to organise (every one deleted, say): the same form, on its own.
    if !all
        .iter()
        .any(|l| l.visible_to(me.id) && crate::curate::may_organise(&me, &l.folder))
    {
        return Ok(Html(crate::ui::gate::first_library(me.role, None, false)).into_response());
    }
    Ok(see_other("/libraries"))
}

/// `POST /libraries/new`: name, kind, shared (the admin's choice; else
/// private, the account's own). Queued; the worker makes its row, then the
/// library's page follows.
pub async fn new_library(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    body: axum::body::Bytes,
) -> Result<Response, Failure> {
    if me.role < Role::User {
        return Err(crate::curate::refuse(&me));
    }
    let f = form(&body);
    let first = field(&f, "first") == "1";
    let name = field(&f, "name").trim().to_owned();
    let kind = Kind::parse(field(&f, "kind")).unwrap_or_else(|| Kind::from_name(&name));
    let shared = field(&f, "shared") == "1";
    if shared && !me.is_admin() {
        return Err(Failure::Forbidden(
            "Only the admin makes shared libraries; yours are your own.".into(),
        ));
    }
    let owner = (!shared).then_some(me.id);
    let owner_name = (!shared).then(|| me.name.clone());
    let n = name.clone();
    let folder = match state
        .query(move |c| {
            Ok(crate::libraries::folder_for(
                &n,
                owner_name.as_deref(),
                &|f| c.library_taken(f).unwrap_or(true),
            ))
        })
        .await
    {
        Err(Failure::NotScanned) => {
            crate::libraries::folder_for(&name, (!shared).then_some(me.name.as_str()), &|_| false)
        }
        other => other?,
    };
    let Some(folder) = folder else {
        let error = "A library's name can't be empty, start with “.” or “~”, hold “/”, or be longer than 64.";
        return if first {
            let setup = me.is_admin() && all_libraries(&state).await?.is_empty();
            Ok((
                StatusCode::BAD_REQUEST,
                Html(crate::ui::gate::first_library(me.role, Some(error), setup)),
            )
                .into_response())
        } else {
            settings_with(
                &state,
                &me,
                None,
                None,
                Some(error),
                StatusCode::BAD_REQUEST,
            )
            .await
        };
    };
    let payload = serde_json::json!({
        "action": "make", "folder": folder, "name": name, "kind": kind.as_str(), "owner": owner,
    });
    let (op, done) = crate::curate::queue(
        &state,
        &me,
        "library",
        payload,
        format!("Make the library {name}"),
    )
    .await?;
    match done {
        Some(s) if s.state == "done" => {
            let url = Library::from_folder(&folder, 0, 0).url();
            Ok(see_other(&url))
        }
        Some(s) if s.state == "failed" => {
            settings_with(
                &state,
                &me,
                None,
                None,
                Some(&s.message),
                StatusCode::CONFLICT,
            )
            .await
        }
        _ => Ok(crate::curate::back_to("/jobs", op)),
    }
}

/// `POST /libraries/remove`: folder, and `confirm=yes` once the page has
/// asked. Deletes a library, by whoever may organise it; queued. Its series
/// go to the trash for the keep time and its row goes, all in one change
/// that Jobs can undo; nothing is erased now.
pub async fn remove_library(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    body: axum::body::Bytes,
) -> Result<Response, Failure> {
    let f = form(&body);
    let folder = field(&f, "folder").to_owned();
    let all = all_libraries(&state).await?;
    let library = all
        .iter()
        .find(|l| l.folder == folder && l.visible_to(me.id) && !l.folder.is_empty())
        .ok_or(Failure::NotFound)?;
    if !may_edit(&me, library) {
        return Err(crate::curate::refuse(&me));
    }
    if field(&f, "confirm") != "yes" {
        // Asked from the page only: without a script or the question seen,
        // back to the library, nothing done.
        let url = format!(
            "/libraries?l={}",
            crate::libraries::encode_path_part(&folder)
        );
        return Ok(see_other(&url));
    }
    let empty = library.series == 0;
    let title = format!("Delete the library {}", library.name);
    let payload = serde_json::json!({ "folder": folder });
    let (op, done) = crate::curate::queue(&state, &me, "drop", payload, title).await?;
    match done {
        Some(s) if s.state == "failed" => {
            settings_with(
                &state,
                &me,
                Some(&folder),
                None,
                Some(&s.message),
                StatusCode::CONFLICT,
            )
            .await
        }
        Some(_) if empty => Ok(see_other("/libraries?done=removed")),
        Some(_) => Ok(see_other("/libraries?done=deleted")),
        None => Ok(crate::curate::back_to("/jobs", op)),
    }
}

// Takeouts (M9, wave 2e): see crate::takeout.

/// What `me` may take out. The admin any library it sees, a user its own,
/// a guest only its libraries kept in the trash since it was made one
/// (while they are).
async fn takeout_choices(
    state: &AppState,
    me: &Viewer,
    all: &[Library],
) -> Result<Vec<Choice>, Failure> {
    let mine = |l: &&Library| match me.role {
        Role::Admin => l.visible_to(me.id),
        Role::User => l.owner() == Some(me.id),
        Role::Guest => false,
    };
    let sizes = match state.query(|c| Ok(c.library_sizes()?)).await {
        Err(Failure::NotScanned) => Default::default(),
        other => other?,
    };
    let mut out: Vec<Choice> = all
        .iter()
        .filter(mine)
        .filter(|l| l.series > 0)
        .map(|l| Choice {
            value: l.folder.clone(),
            name: l.name.clone(),
            line: format!(
                "{} · {} · {}",
                if l.owner().is_some() {
                    "Private"
                } else {
                    "Shared"
                },
                crate::ui::library::plural(l.series, l.kind.words().series),
                crate::html::human_size(sizes.get(&l.folder).copied().unwrap_or(0))
            ),
            colour: l.colour.1,
        })
        .collect();
    if me.role == Role::Guest {
        let id = me.id;
        if let Some(d) = state.accounts(move |a| Ok(a.demotion(id)?)).await? {
            let op = d.op;
            let kept = match state.query(move |c| Ok(c.trash_of_op(op)?)).await {
                Ok(items) => !items.is_empty(),
                Err(Failure::NotScanned) => false,
                Err(e) => return Err(e),
            };
            if kept {
                out.push(Choice {
                    value: "trash".into(),
                    name: "Your private libraries".into(),
                    line: "Kept in the trash since you were made a guest".into(),
                    colour: "var(--dim)",
                });
            }
        }
    }
    Ok(out)
}

async fn takeouts_with(
    state: &AppState,
    me: &Viewer,
    picked: Option<&str>,
    note: Option<&str>,
    error: Option<&str>,
    status: StatusCode,
) -> Result<Response, Failure> {
    let all = all_libraries(state).await?;
    let choices = takeout_choices(state, me, &all).await?;
    let id = me.id;
    let now = crate::accounts::now();
    let kept = state.accounts(move |a| Ok(a.takeouts(id, now)?)).await?;
    let blobs = crate::blobs::BlobStore::new(state.data_dir());
    let mut rows: Vec<TakeoutRow> = kept
        .into_iter()
        .filter_map(|t| {
            let plan = crate::takeout::Plan::from_json(&t.plan)?;
            let sizes: Vec<u64> = (0..plan.chunks.len())
                .filter_map(|n| plan.layout(n, &blobs)?.ok().map(|l| l.len()))
                .collect();
            Some(TakeoutRow {
                id: t.id,
                title: t.title,
                expires: t.expires,
                parts: crate::ui::admin::parts_of(&plan, &sizes),
                bytes: plan.book_bytes(),
                left_out: plan.left_out.clone(),
            })
        })
        .collect();
    rows.reverse();
    let main = crate::ui::admin::takeout(&crate::ui::admin::TakeoutPage {
        choices: &choices,
        picked,
        takeouts: &rows,
        done: note,
        error,
        admin: me.is_admin(),
    });
    let html = settings_page_with(state, me, &all, Here::Takeout, html! {}, main).await?;
    Ok((status, Html(html)).into_response())
}

/// `GET /takeout[?l=<folder>]`: `l` is picked first.
pub async fn takeout_page(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    RawQuery(q): RawQuery,
) -> Result<Response, Failure> {
    let picked = query_value(q.as_deref(), "l");
    let note = q
        .as_deref()
        .is_some_and(|q| q.split('&').any(|p| p == "made"))
        .then_some("The parts are ready: download each one below.");
    takeouts_with(&state, &me, picked.as_deref(), note, None, StatusCode::OK).await
}

/// `POST /takeout`: `l` (repeated): the libraries to take out (folders), or
/// `trash` for a guest's libraries kept in the trash. Plans it and keeps
/// the plan for 7 days; nothing else is written.
pub async fn takeout_make(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    body: axum::body::Bytes,
) -> Result<Response, Failure> {
    let f = form(&body);
    let asked: Vec<String> = f
        .iter()
        .filter(|(k, _)| k == "l")
        .map(|(_, v)| v.clone())
        .collect();
    let all = all_libraries(&state).await?;
    let choices = takeout_choices(&state, &me, &all).await?;
    if asked.is_empty() || !asked.iter().all(|a| choices.iter().any(|c| &c.value == a)) {
        return takeouts_with(
            &state,
            &me,
            None,
            None,
            Some("Choose what to take out, among what is yours to take out."),
            StatusCode::BAD_REQUEST,
        )
        .await;
    }
    let id = me.id;
    let progress = state.accounts(move |a| Ok(a.positions(id)?)).await?;
    let trash = asked.iter().any(|a| a == "trash");
    let demotion = if trash {
        state.accounts(move |a| Ok(a.demotion(id)?)).await?
    } else {
        None
    };
    let chosen: Vec<Library> = all
        .iter()
        .filter(|l| asked.contains(&l.folder) || (trash && l.owner() == Some(id)))
        .cloned()
        .collect();
    let title = chosen
        .iter()
        .map(|l| l.name.clone())
        .collect::<Vec<_>>()
        .join(", ");
    let plan = state
        .query(move |c| {
            let refs: Vec<&Library> = chosen.iter().collect();
            let names = crate::takeout::library_names(&refs);
            let (mut books, mut missing) = (Vec::new(), Vec::new());
            let shelves: Vec<(String, String)> = names
                .iter()
                .filter(|(folder, _)| !trash || asked.contains(folder))
                .cloned()
                .collect();
            let (b, m) = crate::takeout::gather(c, &shelves, &progress)?;
            books.extend(b);
            missing.extend(m);
            if let Some(d) = &demotion {
                let items = c.trash_of_op(d.op)?;
                let names: std::collections::HashMap<String, String> =
                    names.iter().cloned().collect();
                let (b, m) = crate::takeout::gather_trash(c, &items, &names, &progress)?;
                books.extend(b);
                missing.extend(m);
            }
            let shelves: Vec<crate::takeout::Shelf> = names
                .iter()
                .filter_map(|(folder, name)| {
                    let l = chosen.iter().find(|l| &l.folder == folder)?;
                    Some(crate::takeout::Shelf {
                        name: name.clone(),
                        kind: l.kind,
                        shared: l.owner().is_none(),
                    })
                })
                .collect();
            let mut plan = crate::takeout::plan(books, &shelves, crate::takeout::CHUNK_BYTES);
            plan.left_out.extend(missing);
            Ok(plan)
        })
        .await?;
    if plan.chunks.is_empty() {
        return takeouts_with(
            &state,
            &me,
            None,
            None,
            Some("There is no book in that to take out."),
            StatusCode::BAD_REQUEST,
        )
        .await;
    }
    let expires = crate::accounts::now() + crate::takeout::KEEP_DAYS * 86_400;
    let json = plan.to_json();
    let t = if title.is_empty() {
        "Takeout".to_owned()
    } else {
        title
    };
    state
        .accounts(move |a| {
            a.drop_takeouts(crate::accounts::now(), None)?;
            Ok(a.add_takeout(id, &t, expires, &json)?)
        })
        .await?;
    crate::log::info("serve: takeout made", &[("by", &me.name)]);
    Ok(see_other("/takeout?made"))
}

/// `GET /takeout/<id>/<n>`: the `n`th chunk (from 1) of one of the
/// viewer's takeouts, made while it is sent, with byte ranges.
pub async fn takeout_chunk(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    axum::extract::Path((id, n)): axum::extract::Path<(i64, usize)>,
    headers: axum::http::HeaderMap,
) -> Result<Response, Failure> {
    let now = crate::accounts::now();
    let t = state
        .accounts(move |a| Ok(a.takeout(id, now)?))
        .await?
        .filter(|t| t.account == me.id)
        .ok_or(Failure::NotFound)?;
    let plan = crate::takeout::Plan::from_json(&t.plan).ok_or(Failure::NotFound)?;
    let count = plan.chunks.len();
    let layout = n
        .checked_sub(1)
        .and_then(|i| plan.layout(i, &crate::blobs::BlobStore::new(state.data_dir())))
        .ok_or(Failure::NotFound)?
        .map_err(Failure::Internal)?;
    let name = format!("koma-takeout-{id}-part{n}of{count}.zip");
    let len = layout.len();
    crate::serve::ranged(
        &headers,
        len,
        &name,
        "application/zip",
        move |from, to, out| layout.write(from, to, out),
    )
}

/// `POST /takeout/remove`: id. Only the plan goes; nothing else was kept.
pub async fn takeout_remove(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
    body: axum::body::Bytes,
) -> Result<Response, Failure> {
    let f = form(&body);
    let id: i64 = field(&f, "id").parse().map_err(|_| Failure::NotFound)?;
    let account = me.id;
    state
        .accounts(move |a| Ok(a.drop_takeouts(crate::accounts::now(), Some((id, account)))?))
        .await?;
    Ok(see_other("/takeout"))
}
