//! The account page, user management (the admin's), library settings and
//! what an account keeps: the requests that write accounts.db. None of
//! them touch the catalogue or `/library`; a library setting is queued
//! for the worker.

use axum::Extension;
use axum::extract::{RawQuery, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};

use serde_json::json;

use crate::accounts::{Role, SettingChange};
use crate::auth::{Viewer, admin_only, field, form, see_other};
use crate::libraries::{Direction, Kind, Library, colour};
use crate::serve::{AppState, Failure, query_value};
use crate::{b64, kept, pages, password};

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

/// The private libraries of the account `id`, and their series.
fn own(all: &[Library], id: i64) -> (usize, i64) {
    all.iter()
        .filter(|l| l.owner() == Some(id))
        .fold((0, 0), |(n, s), l| (n + 1, s + l.series))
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
    let (account, sessions, passkeys, positions, series_settings) = state
        .accounts(move |a| {
            let account = a.by_id(id)?.ok_or(Failure::NotFound)?;
            let positions = a.kept_count(id, "pos:")? + a.kept_count(id, "epos:")?;
            Ok((
                account,
                a.sessions(id)?,
                a.passkeys(id)?,
                positions,
                a.kept_series(id)?,
            ))
        })
        .await?;
    let html = pages::account(
        &me.me(),
        &visible(&all, me),
        &pages::AccountView {
            account: &account,
            sessions: &sessions,
            current: me.session,
            passkeys: &passkeys,
            positions,
            series_settings,
            own: own(&all, me.id),
            note,
            error,
        },
    );
    // A guest whose private libraries went to the trash is told here too.
    let html = match crate::serve::guest_notice(state, me).await? {
        Some(n) => crate::html::with_notice(html, &n),
        None => html,
    };
    Ok((status, Html(html)).into_response())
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
    let ok = state
        .accounts(move |a| {
            let account = a.by_id(id)?.ok_or(Failure::NotFound)?;
            if !account
                .password
                .as_deref()
                .is_some_and(|p| password::verify(&current, p))
            {
                return Ok(false);
            }
            a.set_password(id, &password::hash(&new), session.as_ref())?;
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
    ask: Option<&pages::Ask>,
) -> Result<Response, Failure> {
    admin_only(me, "manage accounts")?;
    let all = all_libraries(state).await?;
    let rows = state
        .accounts(|a| {
            let mut rows = Vec::new();
            for account in a.all()? {
                rows.push(pages::UserRow {
                    passkeys: a.passkeys(account.id)?.len(),
                    link: a.has_link(account.id)?,
                    series: 0,
                    account,
                });
            }
            Ok(rows)
        })
        .await?;
    let rows: Vec<pages::UserRow> = rows
        .into_iter()
        .map(|mut r| {
            r.series = own(&all, r.account.id).1;
            r
        })
        .collect();
    let html = pages::users(
        &me.me(),
        &visible(&all, me),
        &rows,
        made.as_ref().map(|(n, u)| (n.as_str(), u.as_str())),
        error,
        state.auth(),
        ask,
    );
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
                let ask = pages::Ask::Guest {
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
                let ask = pages::Ask::Remove {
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
    let done = state
        .accounts(move |a| {
            let admin = a.by_id(id)?.ok_or(Failure::NotFound)?;
            if !admin
                .password
                .as_deref()
                .is_some_and(|p| password::verify(&pw, p))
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

/// `GET /settings`.
pub async fn settings_page(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
) -> Result<Response, Failure> {
    settings_with(&state, &me, None, StatusCode::OK).await
}

async fn settings_with(
    state: &AppState,
    me: &Viewer,
    error: Option<&str>,
    status: StatusCode,
) -> Result<Response, Failure> {
    let (all, applied) = match state
        .query(|c| {
            Ok((
                Library::all(c.library_keys()?, &c.library_settings()?),
                c.settings_applied()?,
            ))
        })
        .await
    {
        Err(Failure::NotScanned) => (Vec::new(), 0),
        other => other?,
    };
    let libraries = visible(&all, me);
    let queued: Vec<String> = state
        .accounts(move |a| Ok(a.changes_after(applied)?))
        .await?
        .into_iter()
        .map(|c| c.folder)
        .filter(|f| libraries.iter().any(|l| &l.folder == f))
        .collect();
    let me2 = me.clone();
    let html = pages::settings(
        &me.me(),
        &libraries,
        &move |l| may_edit(&me2, l),
        &queued,
        error,
    );
    Ok((status, Html(html)).into_response())
}

/// `POST /settings`: folder, name, kind, dir, colour, widths. Queued; the worker
/// writes it into the catalogue.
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
    let widths = match field(&f, "widths") {
        "" => Some(library.widths),
        w => w
            .parse::<u8>()
            .ok()
            .filter(|w| crate::libraries::WIDTH_CHOICES.iter().any(|c| c.0 == *w)),
    };
    let change = match (
        Kind::parse(field(&f, "kind")),
        Direction::from_code(field(&f, "dir")),
        colour(field(&f, "colour")),
        widths,
    ) {
        (Some(kind), Some(dir), Some(c), Some(widths))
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
                widths,
            }
        }
        _ => {
            return settings_with(
                &state,
                &me,
                Some("A name (at most 64 characters), a type, a direction, a colour and page copies, please."),
                StatusCode::BAD_REQUEST,
            )
            .await;
        }
    };
    let id = me.id;
    state
        .accounts(move |a| Ok(a.queue_change(&change, id)?))
        .await?;
    Ok(see_other("/settings"))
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
    if me.is_admin() && all_libraries(&state).await?.is_empty() {
        return Ok(Html(crate::ui::gate::first_library(me.role, None)).into_response());
    }
    Ok(see_other("/settings#new"))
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
            Ok((
                StatusCode::BAD_REQUEST,
                Html(crate::ui::gate::first_library(me.role, Some(error))),
            )
                .into_response())
        } else {
            settings_with(&state, &me, Some(error), StatusCode::BAD_REQUEST).await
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
            settings_with(&state, &me, Some(&s.message), StatusCode::CONFLICT).await
        }
        _ => Ok(crate::curate::back_to("/settings", op)),
    }
}

/// `POST /libraries/remove`: folder. Only an empty one, by whoever may
/// organise it; queued.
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
    if library.series > 0 {
        return settings_with(
            &state,
            &me,
            Some("Only an empty library can be removed: move or delete its series first."),
            StatusCode::CONFLICT,
        )
        .await;
    }
    let title = format!("Remove the library {}", library.name);
    let payload = serde_json::json!({ "action": "remove", "folder": folder });
    let (op, done) = crate::curate::queue(&state, &me, "library", payload, title).await?;
    match done {
        Some(s) if s.state == "failed" => {
            settings_with(&state, &me, Some(&s.message), StatusCode::CONFLICT).await
        }
        _ => Ok(crate::curate::back_to("/settings", op)),
    }
}

// Takeouts (M9, wave 2e): see crate::takeout.

/// What `me` may take out: `(value, label)`. The admin any library it sees,
/// a user its own, a guest only its libraries kept in the trash since it
/// was made one (while they are).
async fn takeout_choices(
    state: &AppState,
    me: &Viewer,
    all: &[Library],
) -> Result<Vec<(String, String)>, Failure> {
    let mine = |l: &&Library| match me.role {
        Role::Admin => l.visible_to(me.id),
        Role::User => l.owner() == Some(me.id),
        Role::Guest => false,
    };
    let mut out: Vec<(String, String)> = all
        .iter()
        .filter(mine)
        .filter(|l| l.series > 0)
        .map(|l| {
            let label = if l.owner().is_some() {
                format!("{} (yours)", l.name)
            } else {
                l.name.clone()
            };
            (l.folder.clone(), label)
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
                out.push((
                    "trash".into(),
                    "your private libraries, kept in the trash since you were made a guest".into(),
                ));
            }
        }
    }
    Ok(out)
}

async fn takeouts_with(
    state: &AppState,
    me: &Viewer,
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
    let rows: Vec<pages::TakeoutRow> = kept
        .into_iter()
        .filter_map(|t| {
            let plan = crate::takeout::Plan::from_json(&t.plan)?;
            let chunks = (0..plan.chunks.len())
                .filter_map(|n| plan.layout(n, &blobs)?.ok().map(|l| l.len()))
                .collect();
            Some(pages::TakeoutRow {
                id: t.id,
                title: t.title,
                made: t.made,
                expires: t.expires,
                chunks,
                books: plan.books(),
                bytes: plan.book_bytes(),
                left_out: plan.left_out.clone(),
            })
        })
        .collect();
    let html = pages::takeouts(
        &me.me(),
        &visible(&all, me),
        &pages::TakeoutView {
            takeouts: &rows,
            choices: &choices,
            note,
            error,
        },
    );
    Ok((status, Html(html)).into_response())
}

/// `GET /takeout`.
pub async fn takeout_page(
    State(state): State<AppState>,
    Extension(me): Extension<Viewer>,
) -> Result<Response, Failure> {
    takeouts_with(&state, &me, None, None, StatusCode::OK).await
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
    if asked.is_empty() || !asked.iter().all(|a| choices.iter().any(|(v, _)| v == a)) {
        return takeouts_with(
            &state,
            &me,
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
