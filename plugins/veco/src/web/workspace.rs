use super::*;
use halo_core::HaloTransport;
use halo_plugin::kit::copy_with_feedback;
use serde_json::{Value, json};

mod dependencies;
pub(super) mod discovery;
pub(super) mod insights;
mod library;
pub(super) mod projects;
pub(super) mod reviews;
pub(super) mod snippets;
pub(super) use discovery::Discovery;
pub(super) use library::Library;
pub(super) use projects::Projects;
pub(super) use snippets::Snippets;

pub(super) const SECTIONS: [(&str, &str); 6] = [
    ("inbox", "Inbox"),
    ("reviews", "Review queue"),
    ("discover", "Discover"),
    ("library", "Saved"),
    ("snippets", "Snippets"),
    ("projects", "Projects"),
];

#[derive(Clone, Copy)]
struct Work {
    client: Signal<BrowserTransport>,
    refresh: Signal<u64>,
    flash: EventHandler<Flash>,
    store: Signal<VecoStore>,
    viewer: Signal<String>,
}

impl Work {
    async fn request(
        self,
        method: &str,
        path: &str,
        payload: Option<Value>,
    ) -> Result<Value, String> {
        let client = self.client.peek().clone();
        client
            .request_json(method, &format!("/bff/v1/veco/work/{path}"), payload)
            .await
            .map_err(|e| e.message)
    }

    async fn save(mut self, method: &str, path: String, payload: Value, message: &str) -> bool {
        let saved = self.mutate(method, path, payload, message).await;
        if saved {
            *self.refresh.write() += 1;
        }
        saved
    }

    async fn mutate(self, method: &str, path: String, payload: Value, message: &str) -> bool {
        match self.request(method, &path, Some(payload)).await {
            Ok(data) => {
                if data["status"] == "failed"
                    || data["status"] == "unavailable"
                    || data["status"] == "not_configured"
                {
                    self.flash.call(Flash::error(field(&data, "detail")));
                    return false;
                } else if let Some(reason) = data.get("reason_code").and_then(Value::as_str) {
                    self.flash.call(Flash::info(format!(
                        "{} · {}",
                        reason.replace('_', " "),
                        field(&data, "detail")
                    )));
                } else {
                    self.flash.call(Flash::success(message));
                }
                true
            }
            Err(msg) => {
                self.flash.call(Flash::error(msg));
                false
            }
        }
    }

    fn send(self, method: &'static str, path: String, payload: Value, message: &'static str) {
        spawn(async move {
            self.save(method, path, payload, message).await;
        });
    }
}

pub(in crate::web) fn viewer_name() -> String {
    try_use_context::<Work>()
        .map(|w| (w.viewer)())
        .unwrap_or_default()
}

pub(super) fn use_workspace(
    transport: BrowserTransport,
    store: Signal<VecoStore>,
    username: String,
    flash: EventHandler<Flash>,
) {
    let mut viewer = use_signal(|| username.clone());
    let mut client = use_signal(|| transport.clone());
    let refresh = use_signal(|| 0u64);
    let work = use_context_provider(|| Work {
        client,
        refresh,
        flash,
        store,
        viewer,
    });
    let mut previous = use_signal(|| Value::Null);
    use_effect(use_reactive((&username,), move |(name,)| {
        if *viewer.peek() != name {
            previous.set(Value::Null);
            client.set(transport.clone());
            viewer.set(name);
        }
    }));
    use_effect(move || {
        if viewer.read().is_empty() {
            return;
        }
        let st = store.read();
        let Some(repo) = &st.active_repo else { return };
        let item = json!({"repo":repo.full_name,"kind":if st.blob.is_some(){"file"}else if st.active_patch_num.is_some(){"patch"}else if st.active_ref.as_ref().is_some_and(|r|!r.is_empty()&&r!=&repo.default_branch){"branch"}else{"repo"},
            "branch":st.active_ref.as_ref().filter(|r|!r.is_empty()).unwrap_or(&repo.default_branch),"file_path":st.blob.as_ref().map(|b|&b.path),"target_id":st.active_patch_num.map(|n|n.to_string())});
        if *previous.peek() == item {
            return;
        }
        previous.set(item.clone());
        spawn(async move {
            let _ = work.request("POST", "workspace/recent", Some(item)).await;
        });
    });
}

fn use_data(path: impl Fn() -> String + 'static) -> Result<Value, Element> {
    let work = use_context::<Work>();
    let mut data = use_resource(move || {
        let _ = work.refresh.read();
        let _ = work.viewer.read();
        let url = path();
        async move { work.request("GET", &url, None).await }
    });
    let result = data.read().clone();
    match result {
        Some(Ok(v)) => Ok(v),
        Some(Err(message)) => Err(
            rsx! {div{class:"ws-empty",role:"alert","{message}" button{class:"gbtn sm",onclick:move |_|data.restart(),"Retry"}}},
        ),
        None => Err(rsx! {div{class:"ws-empty",role:"status","Loading…"}}),
    }
}

fn field<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default()
}
fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn number(v: &Value, k: &str) -> u64 {
    v[k].as_u64().unwrap_or_default()
}
fn ago(v: &Value, k: &str) -> String {
    format_ago_iso(field(v, k), page_now_secs())
}
fn repo_url(v: &Value) -> String {
    format!("/{}", encode_path_segments(field(v, "repo_path")))
}
fn repo_api(repo: &str, op: &str) -> String {
    format!("repo/{}/-/{op}", encode_path_segments(repo))
}
fn target(v: &Value) -> String {
    let root = repo_url(v);
    let id = field(v, "target_id");
    match field(v, "kind") {
        "commit" | "ci_failure" => return format!("{root}/-/commit/{}", encode_segment(id)),
        "release" => return format!("{root}/-/releases"),
        "branch" => return format!("{root}/-/tree/{}/", encode_segment(field(v, "branch"))),
        "file" => {
            return crate::source::blob_path(
                field(v, "repo_path"),
                field(v, "branch"),
                field(v, "file_path"),
            );
        }
        "patch" if id.parse::<u64>().is_ok() => return format!("{root}/-/patches/{id}"),
        _ => {}
    }
    for (marker, tab) in [('!', "patches"), ('#', "issues")] {
        if let Some((_, rest)) = field(v, "title").split_once(marker)
            && let Some(n) = rest
                .split_whitespace()
                .next()
                .and_then(|n| n.parse::<u64>().ok())
        {
            return format!("{root}/-/{tab}/{n}");
        }
    }
    root
}

#[component]
fn Empty(text: String) -> Element {
    rsx! {div{class:"ws-empty","{text}"}}
}

#[component]
pub(super) fn WorkspacePulseRail(on_select: EventHandler<String>) -> Element {
    let mut work = use_context::<Work>();
    let mut pin = use_signal(String::new);
    let mut folder = use_signal(|| false);
    let data = match use_data(|| "dashboard".into()) {
        Ok(d) => d,
        Err(v) => return rsx! { aside { class: "dash-side ws stack", {v} } },
    };
    let reviews = &data["review_queue"];
    let queue = list(&reviews["awaiting_my_review"]);
    let mine = list(&reviews["authored_by_me"]);
    let recent = list(&data["continue_working"]);
    let pins = list(&data["pinned"]);
    let unread = number(&data["inbox"], "unread_count");
    rsx! {
        aside { class: "dash-side ws stack", aria_label: "Workspace pulse",
            div { class: "ws-pulse-head",
                span { class: "ws-pulse-label", "Workspace" }
                button {
                    r#type: "button",
                    class: "gbtn sm ghost",
                    onclick: move |_| *work.refresh.write() += 1,
                    "Refresh"
                }
            }
            div { class: "ws-stats ws-pulse-stats",
                for (id, n, label) in [
                    ("inbox", unread, "Unread"),
                    ("reviews", queue.len() as u64, "To review"),
                    ("reviews", mine.len() as u64, "My patches"),
                ] {
                    button {
                        r#type: "button",
                        class: "gbox ws-stat",
                        onclick: move |_| on_select.call(id.into()),
                        strong { "{n}" }
                        span { "{label}" }
                    }
                }
            }
            if !queue.is_empty() {
                section { class: "gbox",
                    div { class: "ws-head ws-title",
                        h3 { "Waiting for you" }
                        button {
                            r#type: "button",
                            class: "gbtn sm ghost",
                            onclick: move |_| on_select.call("reviews".into()),
                            "All ({queue.len()})"
                        }
                    }
                    PatchRows { rows: queue.iter().take(4).cloned().collect::<Vec<_>>() }
                }
            }
            section { class: "gbox",
                h3 { class: "ws-title", "Continue working" }
                if recent.is_empty() {
                    Empty { text: "Open a project or file to pick it up here." }
                }
                for row in recent.iter().take(7) {
                    a { class: "ws-row", href: target(row),
                        div {
                            strong { "{field(row,\"repo_path\")}" }
                            small { "{field(row,\"file_path\")} {field(row,\"branch\")}" }
                        }
                        small { "{ago(row,\"touched_at\")}" }
                    }
                }
            }
            section { class: "gbox",
                h3 { class: "ws-title", "Pinned" }
                for item in pins {
                    {
                        let path = if item["kind"] == "folder" {
                            field(item, "path")
                        } else {
                            field(item, "repo_path")
                        };
                        let id = if item["kind"] == "folder" {
                            path
                        } else {
                            field(item, "repo_uuid")
                        }
                        .to_owned();
                        rsx! {
                            div { class: "ws-row",
                                if item["kind"] == "folder" {
                                    details {
                                        summary { "{path}" }
                                        for r in work.store.read().overview.data().into_iter().flat_map(|o| &o.repos).filter(|r| r.full_name.starts_with(&format!("{path}/"))) {
                                            a { class: "ws-row", href: "/{r.full_name}", "{r.full_name}" }
                                        }
                                    }
                                } else {
                                    a { href: repo_url(item), "{path}" }
                                }
                                button {
                                    r#type: "button",
                                    class: "gbtn sm ghost",
                                    onclick: move |_| work.send("DELETE", format!("workspace/pins/{}", encode_segment(&id)), json!({}), "Unpinned"),
                                    "Unpin"
                                }
                            }
                        }
                    }
                }
                form {
                    class: "ws-form",
                    onsubmit: move |e| {
                        e.prevent_default();
                        let payload = if folder() {
                            json!({"kind": "folder", "path": pin()})
                        } else {
                            json!({"repo": pin()})
                        };
                        spawn(async move {
                            if work.save("POST", "workspace/pins".into(), payload, "Pinned").await {
                                pin.set(String::new());
                            }
                        });
                    },
                    select {
                        aria_label: "Pin type",
                        onchange: move |e| folder.set(e.value() == "folder"),
                        option { value: "repo", "Repo" }
                        option { value: "folder", "Folder" }
                    }
                    input {
                        list: "ws-repos",
                        aria_label: "Pin path",
                        placeholder: "owner/path",
                        value: pin(),
                        oninput: move |e| pin.set(e.value()),
                    }
                    button {
                        class: "gbtn sm",
                        r#type: "submit",
                        disabled: pin().trim().is_empty(),
                        "Pin"
                    }
                }
            }
        }
    }
}

#[component]
pub(super) fn FollowingFeed(#[props(default)] on_discover: Option<EventHandler<()>>) -> Element {
    let data = match use_data(|| "dashboard".into()) {
        Ok(d) => d,
        Err(v) => return rsx! { div { class: "ws", {v} } },
    };
    let rows = list(&data["feed"]).to_vec();
    rsx! {
        div { class: "ws",
            section { class: "gbox",
                div { class: "ws-head ws-title",
                    h3 { "Following" }
                    if let Some(cb) = on_discover {
                        button {
                            r#type: "button",
                            class: "gbtn sm ghost",
                            onclick: move |_| cb.call(()),
                            "Discover"
                        }
                    }
                }
                Events { rows, inbox: false }
            }
        }
    }
}

#[component]
fn PatchRows(rows: Vec<Value>) -> Element {
    rsx! {
        if rows.is_empty(){Empty{text:"No open patches here."}}
        for r in &rows{
            a{class:"ws-row",href:format!("{}/-/patches/{}",repo_url(r),number(r,"number")),
                div{small{"{field(r,\"repo_path\")} · !{number(r,\"number\")}"} strong{"{field(r,\"title\")}"}}
                small{"{field(r,\"author\")} · {ago(r,\"updated_at\")}"}
            }
        }
    }
}

#[component]
pub(super) fn Reviews() -> Element {
    let data = match use_data(|| "review-queue".into()) {
        Ok(d) => d,
        Err(v) => return v,
    };
    rsx! {div{class:"ws-grid",for (key,label) in [("awaiting_my_review","Awaiting review"),("authored_by_me","My open patches")]{
        section{class:"gbox",h3{class:"ws-title","{label}"}PatchRows{rows:list(&data[key]).to_vec()}}
    }}}
}

#[component]
fn Events(rows: Vec<Value>, inbox: bool) -> Element {
    let work = use_context::<Work>();
    rsx! {
        if rows.is_empty(){ Empty{text:if inbox{"No matching notifications."}else{"Watch a repository to follow its activity."}} }
        for r in &rows{
            {
                let id=field(r,"id").to_owned();
                let kind=field(r,"kind").replace('_'," ");
                let unread=inbox && r["read"]==false;
                rsx!{
                    div{class:if unread{"ws-row unread"}else{"ws-row"},
                        a{href:target(r),small{"{field(r,\"repo_path\")} · {kind}"} strong{"{field(r,\"title\")}"} small{"{field(r,\"actor\")} · {ago(r,\"created_at\")}"}}
                        if unread{button{class:"gbtn sm",onclick:move |_|work.send("POST","inbox/read".into(),json!({"ids":[id]}),"Marked read"),"Mark read"}}
                    }
                }
            }
        }
    }
}

#[component]
pub(super) fn Inbox() -> Element {
    let work = use_context::<Work>();
    let mut unread = use_signal(|| false);
    let mut kind = use_signal(String::new);
    let data = use_data(move || format!("inbox?unread={}&kind={}&limit=200", unread(), kind()));
    rsx! {
        section{class:"gbox",
            div{class:"ws-form",
                select{aria_label:"Notification type",onchange:move|e|kind.set(e.value()),
                    for (id,label) in [("","All notifications"),("mention","Mentions"),("assignment","Assignments"),("review_request","Review requests"),("ci_failure","Failed checks")]{
                        option{value:id,"{label}"}
                    }
                }
                button{class:if unread(){"fpill on"}else{"fpill"},aria_pressed:unread(),onclick:move |_|unread.toggle(),"Unread only"}
                button{class:"gbtn sm",onclick:move |_|work.send("POST","inbox/read".into(),json!({"all":true}),"Marked all read"),"Mark all read"}
            }
            match data{Ok(v)=>rsx!{Events{rows:list(&v["items"]).to_vec(),inbox:true}},Err(view)=>view}
        }
    }
}

#[component]
pub(super) fn WatchMenu(repo: String) -> Element {
    let mut open = use_signal(|| false);
    rsx! {
        button{r#type:"button",class:"split-btn-act",title:"Watch preferences",aria_expanded:open(),onclick:move |_|open.toggle(),"▾"}
        if open(){
            div{class:"gbox ws ws-pop",
                div{class:"ws-title ws-head",strong{"Watch preferences"}button{class:"gbtn sm",onclick:move |_|open.set(false),"Close"}}
                WatchOptions{repo,open}
            }
        }
    }
}

#[component]
fn WatchOptions(repo: String, open: Signal<bool>) -> Element {
    let url = repo_api(&repo, "watch/preset");
    let path = url.clone();
    match use_data(move || path.clone()) {
        Err(v) => v,
        Ok(v) => rsx! {WatchForm{repo,open,preset:v}},
    }
}

#[component]
fn WatchForm(repo: String, mut open: Signal<bool>, preset: Value) -> Element {
    let mut work = use_context::<Work>();
    let mut mode = use_signal(|| field(&preset, "mode").to_owned());
    let mut custom = use_signal(|| preset);
    rsx! {div{class:"ws-editor",
        select{aria_label:"Watch preset",value:mode(),onchange:move |e|mode.set(e.value()),
            for (key,name) in [("all","All activity"),("releases","Releases only"),("discussions","Discussions"),("custom","Custom"),("ignore","Ignore")]{
                option{value:key,selected:key==mode(),"{name}"}
            }
        }
        if mode()=="custom"{for k in ["commits","releases","issues","patches","ci"]{
            label{class:"ws-row","{k}" input{r#type:"checkbox",checked:custom.read()[k]==true,onchange:move|e|custom.write()[k]=json!(e.checked())}}
        }}
        button{class:"gbtn primary",onclick:move |_|{
            let mut payload=custom();payload["mode"]=json!(mode());
            let name=repo.clone();
            spawn(async move{
                if work.save("POST",repo_api(&name,"watch/preset"),payload,"Watch preferences updated").await{
                    if let Some(active)=work.store.write().active_repo.as_mut().filter(|r|r.full_name==name){
                        let watching=mode()!="ignore";
                        if active.watching!=watching{
                            active.watchers=if watching{active.watchers+1}else{active.watchers.saturating_sub(1)};
                            active.watching=watching;
                        }
                    }
                    open.set(false);
                }
            });
        },"Save preferences"}
    }}
}
