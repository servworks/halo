use super::*;
use std::collections::{BTreeMap, BTreeSet};

pub(in crate::web) fn use_progress(
    repo: String,
    id: String,
    signed_in: bool,
    tab: Signal<String>,
    mut viewed: Signal<BTreeSet<String>>,
) -> EventHandler<(String, bool)> {
    let work = use_context::<Work>();
    let url = repo_api(
        &repo,
        &format!("patches/changes?id={}", encode_segment(&id)),
    );
    use_resource(move || {
        let active = signed_in && tab() == "files";
        let url = url.clone();
        let _ = work.refresh.read();
        async move {
            if active {
                match work.request("GET", &url, None).await {
                    Ok(report) => viewed.set(
                        list(&report["files"])
                            .iter()
                            .filter(|row| row["review_status"] == "reviewed")
                            .map(|row| field(row, "path").to_owned())
                            .collect(),
                    ),
                    Err(e) => work.flash.call(Flash::error(e)),
                }
            }
        }
    });
    use_callback(move |(path, reviewed): (String, bool)| {
        work.send(
            "POST",
            repo_api(&repo, "patches/review-file"),
            json!({"id":id,"file_path":path,"reviewed":reviewed}),
            "Review progress saved",
        );
    })
}

#[derive(Clone, Copy)]
struct Desk {
    work: Work,
    repo: Signal<String>,
    id: Signal<String>,
    busy: Signal<bool>,
}

impl Desk {
    fn url(self, op: &str) -> String {
        let suffix = if op.is_empty() {
            String::new()
        } else {
            format!("/{op}")
        };
        repo_api(
            &(self.repo)(),
            &format!("patches{suffix}?id={}", encode_segment(&(self.id)())),
        )
    }
    async fn save(mut self, op: &str, mut body: Value, msg: &str) -> bool {
        if *self.busy.peek() {
            return false;
        }
        self.busy.set(true);
        let id = (self.id)();
        let repo = (self.repo)();
        body["id"] = json!(id);
        let saved = self
            .work
            .mutate("POST", repo_api(&repo, &format!("patches/{op}")), body, msg)
            .await;
        if saved && !matches!(op, "pending" | "pending/discard" | "review-file") {
            self.reload().await;
        }
        self.busy.set(false);
        if saved {
            *self.work.refresh.write() += 1;
        }
        saved
    }
    async fn reload(self) {
        let mut store = self.work.store;
        let mut st = store.peek().clone();
        let client = self.work.client.peek().clone();
        let repo = (self.repo)();
        let id = (self.id)();
        st.load_active_tab(&client).await;
        let _ = st.load_patch_mergeable(&client, &repo, &id).await;
        let _ = st.load_patch_diff(&client, &repo, &id).await;
        let mut live = store.write();
        if live.active_patch_num == st.active_patch_num
            && live
                .active_repo
                .as_ref()
                .is_some_and(|r| r.full_name == repo)
        {
            live.patches = st.patches;
            live.patch_mergeability = st.patch_mergeability;
            live.patch_diff = st.patch_diff;
        }
    }
    fn post(self, op: &'static str, body: Value, msg: &'static str) {
        spawn(async move {
            self.save(op, body, msg).await;
        });
    }
}

#[test]
fn stack_rejects_cycles_and_missing_ancestors() {
    use crate::protocol::GitPatch;
    let patch = |id: &str, parent: Option<&str>| GitPatch {
        change_id: Some(id.to_owned()),
        stack_parent_change_id: parent.map(str::to_owned),
        ..Default::default()
    };
    let patches = [
        patch("root", None),
        patch("next", Some("root")),
        patch("last", Some("next")),
        patch("loop", Some("loop")),
    ];
    assert!(valid_parent(&patches, "other", "last"));
    assert!(valid_parent(&patches, "root", ""));
    for id in ["root", "last", "loop", "gone"] {
        assert!(!valid_parent(&patches, "root", id));
    }
}

#[component]
fn Readiness(patch: Value, open: bool) -> Element {
    let desk = use_context::<Desk>();
    let mut strategy = use_signal(|| "merge".to_string());
    let data = match use_panel("readiness") {
        Ok(v) => v,
        Err(v) => return v,
    };
    let queue = &patch["merge_queue"];
    let queued = matches!(field(queue, "status"), "checking" | "queued");
    let auto = patch["auto_merge"]["enabled"] == true;
    let require_co = data["require_codeowners"] == true;
    let co_ok = data["codeowners_satisfied"] == true;
    let matched_co: Vec<String> = list(&data["matched_codeowners"])
        .iter()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect();
    let missing_co: Vec<String> = list(&data["missing_codeowners"])
        .iter()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect();
    let show_co_row = require_co || !matched_co.is_empty();
    rsx! {
        section{class:"gbox",
            h3{class:"ws-title",if !open{"Patch {field(&patch,\"state\")}"}else if data["ready"]==true{"Ready to merge"}else{"Merge checks"}}
            for item in list(&data["items"]).iter().filter(|it| !(show_co_row && field(it, "key") == "codeowners")){
                div{class:"ws-row",
                    div{"{field(item,\"detail\")}" if item["required"]==false{small{"Optional"}}}
                    if item["passed"]==true{span{class:"ws-check","Pass"}}else{span{class:"ws-check failed","Blocked"}}
                }
            }
            if show_co_row {
                div{class:"ws-row",
                    div{
                        strong{"CODEOWNERS"}
                        if !matched_co.is_empty() {
                            div{class:"tag-list",style:"margin-top:4px",
                                for owner in &matched_co {
                                    span{class:"codeowner-badge","@{owner}"}
                                }
                            }
                        }
                        if require_co && !co_ok && !missing_co.is_empty() {
                            small{"Waiting on: {missing_co.join(\", \")}"}
                        }
                    }
                    if require_co {
                        if co_ok {
                            span{class:"ws-check","Pass"}
                        } else {
                            span{class:"ws-check failed","Blocked"}
                        }
                    } else {
                        small{"Optional"}
                    }
                }
            }
            if queue.is_object(){
                div{class:"ws-item",strong{"Queue · {field(queue,\"status\")}"}small{"{field(queue,\"reason\")}"}
                    if !field(queue,"candidate_oid").is_empty(){code{"Candidate {field(queue,\"candidate_oid\")}"}}}
            }
            if open{
                div{class:"ws-item",
                    if queued||auto{
                        if auto{small{"Auto-merge is enabled."}}
                        div{class:"ws-tabs",
                            button{class:"gbtn sm",disabled:(desk.busy)(),onclick:move |_|desk.post("queue/dequeue",json!({}),"Merge cancelled"),"Cancel merge"}
                        }
                    }else{
                        small{"Auto-merge waits for required approvals and checks. Queue runs checks on the merge candidate."}
                        select{aria_label:"Merge strategy",value:strategy(),onchange:move |e|strategy.set(e.value()),
                            option{value:"merge","Merge commit"}option{value:"squash","Squash"}option{value:"rebase","Rebase"}
                        }
                        div{class:"ws-tabs",
                            button{class:"gbtn sm",disabled:(desk.busy)()||data["ready"]!=true,onclick:move |_|desk.post("queue",json!({"strategy":strategy()}),"Queued for merge"),"Queue merge"}
                            button{class:"gbtn sm",disabled:(desk.busy)()||patch["state"]!="open",onclick:move |_|desk.post("auto-merge",json!({"enabled":true,"strategy":strategy()}),"Auto-merge enabled"),"Enable auto-merge"}
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn Reviewers(requested: Vec<Value>, open: bool) -> Element {
    let desk = use_context::<Desk>();
    let mut name = use_signal(String::new);
    let suggestions = use_panel("reviewers/suggest");
    rsx! {
        section{class:"gbox",h3{class:"ws-title","Review requests"}
            for person in &requested{
                {
                    let user=person.as_str().unwrap_or_default().to_owned();
                    rsx!{div{class:"ws-row",strong{"{user}"}if open{button{class:"gbtn sm",disabled:(desk.busy)(),onclick:move |_|desk.post("reviewers",json!({"remove":[user]}),"Request removed"),"Remove"}}}}
                }
            }
            if open{
                div{class:"ws-form",input{placeholder:"Username",aria_label:"Reviewer",value:name(),oninput:move |e|name.set(e.value())}
                    button{class:"gbtn sm",disabled:(desk.busy)()||name().trim().is_empty(),onclick:move |_|{
                        spawn(async move {if desk.save("reviewers",json!({"add":[name().trim()]}),"Review requested").await{name.set(String::new());}});
                    },"Request"}
                }
                match suggestions{
                    Ok(rows)=>rsx!{for row in list(&rows).iter().filter(|r|!requested.contains(&r["username"])){
                        {
                            let user=field(row,"username").to_owned();
                            let is_co=row["is_codeowner"]==true;
                            let commits=number(row,"commit_count");
                            rsx!{div{class:"ws-row",
                                div{
                                    div{class:"inline-actions",style:"gap:6px",
                                        strong{"{user}"}
                                        if is_co{span{class:"codeowner-badge","CODEOWNER"}}
                                    }
                                    if is_co && commits==0{
                                        small{"Matched via CODEOWNERS"}
                                    }else{
                                        small{"{commits} commits on these files"}
                                    }
                                }
                                button{class:"gbtn sm",onclick:move |_|name.set(user.clone()),"Select"}
                            }}
                        }
                    }},
                    Err(v)=>v
                }
            }else if requested.is_empty(){Empty{text:"No reviewers requested."}}
        }
    }
}

#[component]
fn Stack(patch: Value, open: bool) -> Element {
    let mut editing = use_signal(|| false);
    let mut strategy = use_signal(|| "rebase".to_string());
    let mut desk = use_context::<Desk>();
    let data = match use_panel("stack") {
        Ok(v) => v,
        Err(v) => return v,
    };
    let merge_order = list(&data["merge_order"]);
    let mut nodes = list(&data["nodes"]).to_vec();
    nodes.sort_by_key(|row| {
        let pos = merge_order
            .iter()
            .position(|id| *id == row["patch_id"])
            .unwrap_or(usize::MAX);
        (pos, number(row, "number"))
    });
    let stack_id = {
        let sid = field(&patch, "stack_id");
        if sid.is_empty() {
            field(&data, "stack_id").to_owned()
        } else {
            sid.to_owned()
        }
    };
    let has_cycle = data["has_cycle"] == true;
    rsx! {section{class:"gbox",div{class:"ws-head ws-title",
            h3{"Stack · merge order"}
            if open{button{class:"gbtn sm",disabled:(desk.busy)(),onclick:move |_|editing.toggle(),if editing(){"Cancel"}else{"Edit stack"}}}
        }
        if editing() && open{StackEditor{patch:patch.clone(),on_close:move |_|editing.set(false)}}
        if !stack_id.is_empty(){div{class:"ws-item",strong{"{stack_id}"}}}
        if has_cycle{Empty{text:"Circular dependency. Edit the stack before merging."}}
        for row in &nodes{
            a{class:"ws-row",href:format!("/{}/-/patches/{}",(desk.repo)(),number(row,"number")),
                div{strong{"!{number(row,\"number\")} · {field(row,\"title\")}"}
                    if let Some(parent)=nodes.iter().find(|p|p["patch_id"]==row["parent_patch_id"]){small{"Depends on !{number(parent,\"number\")}"}}
                    for reason in list(&row["blocked_reasons"]){small{"{reason.as_str().unwrap_or_default()}"}}
                }
                if let Some(idx)=merge_order.iter().position(|id|*id==row["patch_id"]){small{"{idx+1}"}}
            }
        }
        if open && !has_cycle && (!stack_id.is_empty() || nodes.len() > 1) {
            div{class:"ws-item",
                div{class:"ws-tabs",
                    {
                        let sid_r = stack_id.clone();
                        rsx! {
                            button{
                                class:"gbtn sm",
                                disabled:(desk.busy)(),
                                onclick:move |_|{
                                    let sid = sid_r.clone();
                                    spawn(async move {
                                        if *desk.busy.peek() { return; }
                                        desk.busy.set(true);
                                        let client = desk.work.client.peek().clone();
                                        let repo = (desk.repo)();
                                        let req = crate::protocol::StackRestackReq {
                                            stack_id: (!sid.is_empty()).then_some(sid.clone()),
                                            patch_id: sid.is_empty().then(|| (desk.id)()),
                                        };
                                        match VecoStore::restack_patch_stack(&client, &repo, &req).await {
                                            Ok(rep) => {
                                                let msg = if rep.conflicts.is_empty() {
                                                    format!("Restacked {} patch(es)", rep.restacked.len())
                                                } else {
                                                    format!(
                                                        "Restacked {} patch(es); conflicts: {}",
                                                        rep.restacked.len(),
                                                        rep.conflicts.join(", ")
                                                    )
                                                };
                                                desk.work.flash.call(if rep.conflicts.is_empty() {
                                                    Flash::success(msg)
                                                } else {
                                                    Flash::info(msg)
                                                });
                                                desk.reload().await;
                                                *desk.work.refresh.write() += 1;
                                            }
                                            Err(e) => desk.work.flash.call(Flash::error(e.message)),
                                        }
                                        desk.busy.set(false);
                                    });
                                },
                                "Restack Stack"
                            }
                        }
                    }
                    select{aria_label:"Stack merge strategy",value:strategy(),onchange:move |e|strategy.set(e.value()),
                        option{value:"rebase","Rebase"}option{value:"merge","Merge"}option{value:"squash","Squash"}
                    }
                    {
                        let sid_m = stack_id.clone();
                        rsx! {
                            button{
                                class:"gbtn sm primary",
                                disabled:(desk.busy)(),
                                onclick:move |_|{
                                    let sid = sid_m.clone();
                                    let strat = strategy();
                                    spawn(async move {
                                        if *desk.busy.peek() { return; }
                                        desk.busy.set(true);
                                        let client = desk.work.client.peek().clone();
                                        let repo = (desk.repo)();
                                        let req = crate::protocol::StackMergeReq {
                                            stack_id: (!sid.is_empty()).then_some(sid.clone()),
                                            patch_id: sid.is_empty().then(|| (desk.id)()),
                                            strategy: Some(strat),
                                            delete_branches: Some(false),
                                        };
                                        match VecoStore::merge_patch_stack(&client, &repo, &req).await {
                                            Ok(rep) => {
                                                let msg = match (&rep.stopped_at, &rep.reason) {
                                                    (Some(at), Some(reason)) => format!(
                                                        "Merged {} patch(es); stopped at {at}: {reason}",
                                                        rep.merged.len()
                                                    ),
                                                    (Some(at), None) => format!(
                                                        "Merged {} patch(es); stopped at {at}",
                                                        rep.merged.len()
                                                    ),
                                                    _ => format!("Merged {} patch(es) in stack", rep.merged.len()),
                                                };
                                                desk.work.flash.call(if rep.stopped_at.is_none() {
                                                    Flash::success(msg)
                                                } else {
                                                    Flash::info(msg)
                                                });
                                                desk.reload().await;
                                                *desk.work.refresh.write() += 1;
                                            }
                                            Err(e) => desk.work.flash.call(Flash::error(e.message)),
                                        }
                                        desk.busy.set(false);
                                    });
                                },
                                "Merge Stack"
                            }
                        }
                    }
                }
            }
        }
    }}
}

fn valid_parent<'a>(
    patches: &'a [crate::protocol::GitPatch],
    change: &str,
    mut parent: &'a str,
) -> bool {
    let mut seen = BTreeSet::new();
    while !parent.is_empty() {
        if parent == change || !seen.insert(parent) {
            return false;
        }
        let Some(next) = patches
            .iter()
            .find(|p| p.change_id.as_deref() == Some(parent))
        else {
            return false;
        };
        parent = next.stack_parent_change_id.as_deref().unwrap_or_default();
    }
    true
}

#[component]
fn StackEditor(patch: Value, on_close: EventHandler<()>) -> Element {
    let desk = use_context::<Desk>();
    let original = field(&patch, "change_id");
    let num = number(&patch, "number");
    let mut change = use_signal(|| {
        if original.is_empty() {
            format!("patch-{num}")
        } else {
            original.to_owned()
        }
    });
    let mut stack = use_signal(|| field(&patch, "stack_id").to_owned());
    let mut parent = use_signal(|| field(&patch, "stack_parent_change_id").to_owned());
    let store = desk.work.store.read();
    let patches = store.patches.data().map(Vec::as_slice).unwrap_or_default();
    let change_id = change().trim().to_owned();
    let duplicate = patches
        .iter()
        .any(|p| p.number != num && p.change_id.as_deref() == Some(&change_id));
    let candidates = patches
        .iter()
        .filter_map(|p| {
            let id = p.change_id.as_deref()?;
            (p.number != num && !id.is_empty() && valid_parent(patches, &change_id, id))
                .then_some((id, p))
        })
        .collect::<Vec<_>>();
    let missing = !parent.read().is_empty() && !candidates.iter().any(|(id, _)| *id == parent());
    let disabled = (desk.busy)() || change_id.is_empty() || duplicate || missing;
    rsx! {form{class:"ws-editor",onsubmit:move |evt|{
        evt.prevent_default();
        if disabled{return}
        let body=json!({"change_id":change_id,"stack_id":Some(stack().trim().to_owned()).filter(|s|!s.is_empty()),
            "stack_parent_change_id":Some(parent()).filter(|s|!s.is_empty())});
        spawn(async move{if desk.save("stack",body,"Stack updated").await{on_close.call(())}});
    },
        label{"Stack name" input{aria_label:"Stack name",placeholder:"Optional group",value:stack(),oninput:move |e|stack.set(e.value())}}
        label{"Change ID" input{required:true,aria_label:"Change ID",readonly:!original.is_empty(),value:change(),oninput:move|e|change.set(e.value())}}
        if duplicate{small{role:"alert","Another patch already uses that change ID."}}
        label{"Parent patch" select{aria_label:"Parent patch",value:parent(),onchange:move|e|parent.set(e.value()),
            option{value:"",selected:parent().is_empty(),"No parent"}
            if missing{option{value:parent(),selected:true,disabled:true,"Unavailable or circular — choose another"}}
            for (id,p) in &candidates{option{value:"{id}",selected:parent()==*id,"!{p.number} · {p.title}"}}
        }}
        if candidates.is_empty(){small{"Save a change ID on the parent patch first to link it here."}}
        div{class:"ws-tabs",
            button{r#type:"submit",class:"gbtn sm primary",disabled,"Save stack"}
            if !stack().is_empty()||!parent().is_empty(){button{r#type:"button",class:"gbtn sm",onclick:move |_|{stack.set(String::new());parent.set(String::new());},"Clear group and parent"}}
        }
    }}
}

#[component]
fn Timeline() -> Element {
    let data = match use_panel("timeline") {
        Ok(v) => v,
        Err(v) => return v,
    };
    rsx! {section{class:"gbox",h3{class:"ws-title","Timeline"}
        div{class:"ws-scroll",for row in list(&data){
            div{class:"ws-row",div{strong{"{field(row,\"actor\")} · {field(row,\"kind\")}"}small{"{field(row,\"summary\")}"}}small{"{ago(row,\"timestamp\")}"}}
        }}
    }}
}

#[component]
fn Conflicts() -> Element {
    let data = match use_panel("conflicts") {
        Ok(v) => v,
        Err(v) => return v,
    };
    if data["has_conflicts"] != true && list(&data["jj_conflicts"]).is_empty() {
        return rsx! {};
    }
    rsx! {for report in [data]{ConflictEditor{key:"{field(&report,\"head_oid\")}:{field(&report,\"base_oid\")}",report}}}
}

#[component]
fn ConflictEditor(report: Value) -> Element {
    let desk = use_context::<Desk>();
    let files = list(&report["files"]);
    let jj_conflicts: Vec<crate::protocol::JjFileConflict> =
        serde_json::from_value(report["jj_conflicts"].clone()).unwrap_or_default();
    let mut edits = use_signal(|| {
        let mut map: BTreeMap<String, String> = files
            .iter()
            .map(|r| {
                (
                    field(r, "path").to_owned(),
                    field(r, "merged_content").to_owned(),
                )
            })
            .collect();
        for c in &jj_conflicts {
            map.entry(c.path.clone())
                .or_insert_with(|| c.conflict_markers.clone());
        }
        map
    });
    let edit_paths: Vec<String> = edits.read().keys().cloned().collect();
    let binary = files.iter().any(|r| r["is_binary"] == true)
        || jj_conflicts
            .iter()
            .any(|c| c.bases.iter().any(|t| t.is_binary) || c.adds.iter().any(|t| t.is_binary));
    let markers = edits.read().values().any(|text| {
        text.lines()
            .any(|s| s.starts_with("<<<<<<<") || s.starts_with(">>>>>>>") || s == "=======")
    });
    rsx! {
        if !jj_conflicts.is_empty() {
            crate::web::visuals::JjConflictsCards { conflicts: jj_conflicts }
        }
        section{class:"gbox",
            h3{class:"ws-title","Resolve conflicts · {edit_paths.len()}"}
            if binary{Empty{text:"Resolve binary conflicts in a local checkout."}}
            else{
                for path in edit_paths{
                    {
                        let value=edits.read().get(&path).cloned().unwrap_or_default();
                        rsx!{label{class:"ws-item",strong{"{path}"}
                            textarea{class:"ws-code",rows:"12",value,oninput:move |e|{edits.write().insert(path.clone(),e.value());}}
                        }}
                    }
                }
                div{class:"ws-form",
                    button{class:"gbtn sm",disabled:markers||(desk.busy)(),onclick:move |_|desk.post("resolve-conflicts",json!({"resolutions":edits(),"base_oid":report["base_oid"],"head_oid":report["head_oid"]}),"Resolution committed"),"Commit resolution"}
                    if markers{small{"Remove all conflict markers first."}}
                }
            }
        }
    }
}
fn use_panel(op: &'static str) -> Result<Value, Element> {
    let desk = use_context::<Desk>();
    use_data(move || desk.url(op))
}

#[component]
pub(in crate::web) fn ReviewDesk(repo: String, id: String) -> Element {
    let mut work = use_context::<Work>();
    let repo = use_signal(|| repo);
    let id = use_signal(|| id);
    let busy = use_signal(|| false);
    let desk = use_context_provider(|| Desk {
        work,
        repo,
        id,
        busy,
    });
    let patch = match use_data(move || desk.url("")) {
        Ok(p) => p,
        Err(v) => return v,
    };
    let open = matches!(field(&patch, "state"), "open" | "draft");
    rsx! {
        div{class:"ws stack",
            div{class:"ws-head",
                h2{"Review revision {list(&patch[\"revisions\"]).len()}"}
                button{class:"gbtn sm",disabled:busy(),onclick:move |_|{
                    *work.refresh.write()+=1;
                    spawn(async move {desk.reload().await;});
                },"Refresh review"}
            }
            div{class:"ws-grid ws-review",
                div{class:"stack",
                    Changes{open}
                    Threads{comments:list(&patch["comments"]).to_vec(),open,head:field(&patch,"head_oid").to_owned()}
                    if open{Conflicts{}}
                }
                div{class:"stack",
                    Readiness{patch:patch.clone(),open}
                    Reviewers{requested:list(&patch["requested_reviewers"]).to_vec(),open}
                    Stack{patch:patch.clone(),open}
                    Timeline{}
                }
            }
        }
    }
}

#[component]
fn Changes(open: bool) -> Element {
    let desk = use_context::<Desk>();
    let data = match use_panel("changes") {
        Ok(v) => v,
        Err(v) => return v,
    };
    let files = list(&data["files"]);
    let delta = list(&data["delta"]["files"]);
    let head = field(&data, "head_oid").to_string();
    rsx! {
        section{class:"gbox",
            h3{class:"ws-title",if data["last_reviewed_head_oid"].is_string(){"Changes since your last review"}else{"All changes"}}
            if delta.is_empty(){Empty{text:"No new changes."}}
            for file in delta{
                details{class:"ws-item",key:"{field(file,\"path\")}",
                    summary{"{field(file,\"path\")}  "
                        span{class:"diff-stat-add","+{number(file,\"additions\")} "}
                        span{class:"diff-stat-del","−{number(file,\"deletions\")}"}
                    }
                    if file["is_binary"]==true{"Binary file"}else{
                        div{class:"ws-diff",{render_diff_table(field(file,"patch"),Some(field(file,"path")),false)}}
                    }
                }
            }
            h3{class:"ws-title","Viewed {number(&data,\"reviewed_count\")} / {files.len()}"}
            for f in files{
                {
                    let path=field(f,"path").to_owned();
                    let checked=f["review_status"]=="reviewed";
                    rsx!{label{class:"ws-row",key:"{path}",
                        span{"{path}" if f["review_status"]=="changed_since_review"{small{"Changed since review"}}}
                        input{r#type:"checkbox",checked,disabled:(desk.busy)(),onchange:move |_|desk.post("review-file",json!({"file_path":path,"reviewed":!checked}),"Review progress saved")}
                    }}
                }
            }
        }
        if open{
            for rev in [head]{Batch{key:"{rev}",head:rev,paths:files.iter().map(|f|field(f,"path").to_string()).collect::<Vec<_>>()}}
        }
    }
}

#[component]
fn Batch(head: String, paths: Vec<String>) -> Element {
    let desk = use_context::<Desk>();
    let mut path = use_signal(String::new);
    let mut start = use_signal(String::new);
    let mut end = use_signal(String::new);
    let mut text = use_signal(String::new);
    let mut replacement = use_signal(String::new);
    let mut suggest = use_signal(|| false);
    let mut summary = use_signal(String::new);
    let mut verdict = use_signal(|| "comment".to_string());
    let pending = match use_panel("pending") {
        Ok(v) => v,
        Err(v) => return v,
    };
    let drafts = list(&pending);
    let line = start().parse::<u32>().unwrap_or_default();
    let last = if end().is_empty() {
        line
    } else {
        end().parse::<u32>().unwrap_or_default()
    };
    let invalid = !path().is_empty() && (line == 0 || last < line);
    rsx! {
        section{class:"gbox",
            h3{class:"ws-title","Pending review · {drafts.len()}"}
            for row in drafts{
                div{class:"ws-item",
                    if row["location"].is_object(){small{"{field(&row[\"location\"],\"file_path\")} · L{number(&row[\"location\"],\"line\")}"}}
                    if row["reply_to"].is_string(){small{"Thread reply"}}
                    p{class:"ws-text","{field(row,\"body\")}"}
                    if row["location"]["suggestion"].is_string(){pre{"{field(&row[\"location\"],\"suggestion\")}"}}
                }
            }
            div{class:"ws-editor",
                small{"Only you can see these comments until you submit."}
                div{class:"ws-range",
                    select{aria_label:"Review file",value:path(),onchange:move |e|path.set(e.value()),
                        option{value:"","General comment"}
                        for name in paths{option{value:"{name}","{name}"}}
                    }
                    input{r#type:"number",min:"1",aria_label:"First line",placeholder:"From",disabled:path().is_empty(),value:start(),oninput:move |e|start.set(e.value())}
                    input{r#type:"number",min:"1",aria_label:"Last line",placeholder:"To",disabled:path().is_empty(),value:end(),oninput:move |e|end.set(e.value())}
                }
                textarea{rows:"3",aria_label:"Draft comment",placeholder:"Leave a review comment…",value:text(),oninput:move |e|text.set(e.value())}
                if !path().is_empty(){
                    label{class:"ws-tabs",input{r#type:"checkbox",checked:suggest(),onchange:move |_|suggest.toggle()} "Suggest replacement on the new side"}
                    if suggest(){textarea{rows:"4",class:"ws-code",aria_label:"Replacement",placeholder:"Replacement text",value:replacement(),oninput:move |e|replacement.set(e.value())}}
                }
                div{class:"ws-tabs",
                    button{class:"gbtn sm",disabled:(desk.busy)()||invalid||text().trim().is_empty(),onclick:move |_|{
                        let location=(!path().is_empty()).then(||json!({"file_path":path(),"line":line,"end_line":last,"side":"new","commit_oid":head,"suggestion":suggest().then(&*replacement)}));
                        let body=json!({"body":text(),"location":location});
                        spawn(async move {if desk.save("pending",body,"Draft saved").await{
                            text.set(String::new());replacement.set(String::new());suggest.set(false);
                        }});
                    },"Add to review"}
                    if !drafts.is_empty(){
                        button{class:"gbtn sm ghost",disabled:(desk.busy)(),onclick:move |_|desk.post("pending/discard",json!({}),"Drafts discarded"),"Discard all"}
                    }
                }
            }
            if !drafts.is_empty(){
                div{class:"ws-editor",
                    textarea{rows:"2",aria_label:"Summary",placeholder:"Review summary",value:summary(),oninput:move |e|summary.set(e.value())}
                    div{class:"ws-tabs",
                        select{aria_label:"Review verdict",value:verdict(),onchange:move |e|verdict.set(e.value()),
                            option{value:"comment","Comment"}option{value:"accept","Approve"}option{value:"reject","Request changes"}
                        }
                        button{class:"gbtn sm primary",disabled:(desk.busy)(),onclick:move |_|{
                            spawn(async move{if desk.save("pending/submit",json!({"summary":summary(),"verdict":verdict()}),"Review submitted").await{
                                summary.set(String::new());verdict.set("comment".into());
                            }});
                        },"Submit batch"}
                    }
                }
            }
        }
    }
}

#[component]
fn Threads(comments: Vec<Value>, open: bool, head: String) -> Element {
    let desk = use_context::<Desk>();
    let mut reply = use_signal(String::new);
    let mut message = use_signal(String::new);
    if comments.is_empty() {
        return rsx! {};
    }
    rsx! {
        section{class:"gbox",h3{class:"ws-title","Review threads"}
            for row in comments.iter().filter(|c|!c["reply_to"].is_string()){
                {
                    let id=field(row,"id").to_owned();
                    let resolve=id.clone();
                    let apply=id.clone();
                    let respond=id.clone();
                    let loc=&row["location"];
                    let resolved=row["resolved"]==true;
                    rsx!{article{class:"ws-item",key:"{id}",
                        strong{"{field(row,\"author\")}"}
                        if loc.is_object(){small{"{field(loc,\"file_path\")} · L{number(loc,\"line\")}" if loc["end_line"].is_number(){"–{number(loc,\"end_line\")}"}}}
                        p{class:"ws-text","{field(row,\"body\")}"}
                        if loc["suggestion"].is_string(){
                            pre{"{field(loc,\"suggestion\")}"}
                            if loc["commit_oid"]!=head{small{"Outdated suggestion"}}
                            else if open && !resolved{
                                div{button{class:"gbtn sm",disabled:(desk.busy)(),onclick:move |_|desk.post("apply-suggestion",json!({"comment_id":apply}),"Suggestion applied"),"Apply suggestion"}}
                            }
                        }
                        for child in comments.iter().filter(|c|c["reply_to"]==id){
                            div{class:"ws-item",small{"↳ {field(child,\"author\")}"}p{class:"ws-text","{field(child,\"body\")}"}}
                        }
                        if open{
                            div{class:"ws-tabs",
                                button{class:"gbtn sm",disabled:(desk.busy)(),onclick:move |_|desk.post("resolve-thread",json!({"comment_id":resolve,"resolved":!resolved}),"Thread updated"),if resolved{"Reopen thread"}else{"Resolve thread"}}
                                button{class:"gbtn sm",onclick:move |_|{reply.set(respond.clone());message.set(String::new());},"Reply"}
                            }
                            if reply()==id{
                                textarea{aria_label:"Reply",value:message(),oninput:move |e|message.set(e.value())}
                                button{class:"gbtn sm",disabled:(desk.busy)()||message().trim().is_empty(),onclick:move |_|{
                                    spawn(async move {if desk.save("pending",json!({"body":message(),"reply_to":reply()}),"Reply added to review").await{reply.set(String::new());}});
                                },"Add reply to review"}
                            }
                        }
                    }}
                }
            }
        }
    }
}
