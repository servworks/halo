use super::*;

pub(in crate::web) const TOOLS: [(&str, &str); 8] = [
    ("health", "Health"),
    ("ownership", "Ownership & churn"),
    ("deps", "Dependencies"),
    ("references", "References"),
    ("related", "Related projects"),
    ("reputation", "Recognition"),
    ("changelog", "Changelog"),
    ("commands", "Git & Jujutsu"),
];

#[component]
pub(in crate::web) fn Insights(repo: String, section: String) -> Element {
    let work = use_context::<Work>();
    if section == "changelog" {
        return rsx! {Changelog{repo}};
    }
    if section == "deps" {
        return rsx! {super::dependencies::DependencyGraph{repo}};
    }
    let url = repo_api(&repo, &section);
    let data = match use_data(move || url.clone()) {
        Ok(v) => v,
        Err(view) => return view,
    };
    let label = TOOLS
        .iter()
        .find(|(k, _)| *k == section)
        .map(|(_, n)| *n)
        .unwrap_or_default();
    rsx! {
        section{class:"gbox ws",
            h3{class:"ws-title","{label}"}
            if section=="health"{
                div{class:"ws-item",
                    strong{"{number(&data,\"score\")} / 100"}
                    progress{max:"100",value:number(&data,"score").to_string(),aria_label:"Health score"}
                    div{class:"ws-tabs",
                        for (key,value) in data["hygiene"].as_object().into_iter().flatten(){
                            span{class:if value==true{"fpill on"}else{"fpill"},"{key.trim_start_matches(\"has_\").replace('_',\" \")}"}
                        }
                    }
                }
                for (id,tab) in [("activity","commits"),("review","patches"),("build","commits")]{
                    a{class:"ws-row",href:"/{repo}/-/{tab}",
                        strong{"{id}"}
                        div{for (key,value) in data[id].as_object().into_iter().flatten().filter(|(_,v)|v.is_u64()){
                            small{"{key.replace('_',\" \")} · {value}"}
                        }}
                    }
                }
            }else if section=="ownership"{
                if !field(&data,"codeowners_path").is_empty() || !list(&data["codeowners_rules"]).is_empty() {
                    div{class:"ws-item",
                        div{class:"inline-actions",style:"gap:8px;flex-wrap:wrap",
                            strong{"CODEOWNERS"}
                            if !field(&data,"codeowners_path").is_empty(){
                                code{"{field(&data,\"codeowners_path\")}"}
                            }
                        }
                        for rule in list(&data["codeowners_rules"]){
                            div{class:"ws-row",
                                code{"{field(rule,\"pattern\")}"}
                                div{class:"tag-list",
                                    for owner in list(&rule["owners"]){
                                        if let Some(name)=owner.as_str(){
                                            span{class:"codeowner-badge","{name}"}
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                div{class:"ws-item",
                    strong{"Directory activity · {number(&data,\"scanned_commits\")} commits"}
                    for d in list(&data["dir_ownership"]).iter().take(50){
                        {
                            let name=field(d,"directory");
                            let owners=list(&d["contributors"]).iter().take(3).map(|v|field(v,"author")).collect::<Vec<_>>().join(", ");
                            let co_list: Vec<String>=list(&d["codeowners"]).iter().filter_map(|v|v.as_str().map(str::to_owned)).collect();
                            let n=number(d,"total_commits");
                            rsx!{div{class:"ws-row",
                                div{
                                    div{class:"inline-actions",style:"gap:6px;flex-wrap:wrap",
                                        code{"{name}"}
                                        for co in &co_list{
                                            span{class:"codeowner-badge","{co}"}
                                        }
                                    }
                                    small{"{owners}"}
                                }
                                progress{max:number(&data,"scanned_commits").max(1).to_string(),value:n.to_string(),aria_label:"{name} commits"}
                                small{"{n} commits"}
                            }}
                        }
                    }
                }
                h3{class:"ws-title","Frequently changed files"}
                for f in list(&data["hotspots"]){
                    a{class:"ws-row",href:crate::source::blob_path(&repo,field(&data,"rev"),field(f,"path")),
                        code{"{field(f,\"path\")}"} small{"{number(f,\"commits\")} commits · +{number(f,\"additions\")} −{number(f,\"deletions\")}"}
                    }
                }
            }else if section=="references"{
                if list(&data["references"]).is_empty(){Empty{text:"No linked references."}}
                for r in list(&data["references"]){
                    a{class:"ws-row",href:format!("/{}",field(r,"target_repo")),
                        div{small{"{field(r,\"source_kind\")} → {field(r,\"target_repo\")} · {field(r,\"target_kind\")}"}strong{"{field(r,\"target_title\")}"}}
                        small{"{field(r,\"target_state\")}"}
                    }
                }
            }else if section=="related"{
                if list(&data).is_empty(){Empty{text:"No related public repositories."}}
                for r in list(&data){
                    a{class:"ws-row",href:format!("/{}",field(r,"path")),div{strong{"{field(r,\"path\")}"}small{"{field(r,\"description\")}"}}}
                }
            }else if section=="reputation"{
                if list(&data["contributors"]).is_empty(){Empty{text:"No contributor activity yet."}}
                for c in list(&data["contributors"]){
                    a{class:"ws-row",href:format!("/u/{}",encode_segment(field(c,"username"))),
                        strong{"{field(c,\"username\")}"}small{"{number(c,\"commits\")} commits · {number(c,\"reviews_given\")} reviews · {number(c,\"active_endorsements\")} endorsements"}
                    }
                }
            }else if section=="commands"{
                for cmd in data.as_object().into_iter().flatten().filter_map(|(_,v)|v.as_str()).filter(|s|!s.is_empty()){
                    {let val=cmd.to_owned();rsx!{div{class:"ws-row",code{"{cmd}"}button{class:"gbtn sm",onclick:move |_|copy_with_feedback(&val,work.flash,"Command copied"),"Copy"}}}}
                }
            }
        }
    }
}

#[component]
fn Changelog(repo: String) -> Element {
    let work = use_context::<Work>();
    let mut from = use_signal(String::new);
    let mut to = use_signal(|| "HEAD".to_owned());
    let mut text = use_signal(String::new);
    rsx! {
        section{class:"gbox ws",
            h3{class:"ws-title","Release notes"}
            form{class:"ws-form",onsubmit:move|e|{
                e.prevent_default();
                let path=repo_api(&repo,&format!("releases/compare?from={}&to={}",encode_segment(&from()),encode_segment(&to())));
                spawn(async move{match work.request("GET",&path,None).await{
                    Ok(report)=>text.set(field(&report,"markdown_changelog").to_owned()),Err(e)=>work.flash.call(Flash::error(e))
                }});
            },
                input{placeholder:"From tag or commit",required:true,value:from(),oninput:move|e|from.set(e.value())}
                input{aria_label:"To tag or commit",required:true,value:to(),oninput:move|e|to.set(e.value())}
                button{class:"gbtn sm",r#type:"submit","Generate"}
            }
            if !text().is_empty(){div{class:"ws-editor",
                textarea{aria_label:"Release notes",rows:"14",value:text(),oninput:move |e|text.set(e.value())}
                button{class:"gbtn",onclick:move |_|copy_with_feedback(&text(),work.flash,"Copied changelog"),"Copy Markdown"}
            }}
        }
    }
}

#[component]
pub(in crate::web) fn FileTools(
    repo: String,
    revision: String,
    path: String,
    permalink_ref: String,
    selection: Signal<Option<crate::source::Lines>>,
) -> Element {
    let work = use_context::<Work>();
    let mut open = use_signal(|| false);
    let url = repo_api(
        &repo,
        &format!(
            "evolution?rev={}&path={}",
            encode_segment(&revision),
            encode_segment(&path)
        ),
    );
    let name = repo.clone();
    rsx! {
        button{class:"blob-icon-btn",title:"File evolution",aria_pressed:open(),onclick:move |_|open.toggle(),Icon{name:"activity".to_owned(),size:14}}
        if !work.viewer.read().is_empty(){
            button{class:"blob-icon-btn",title:"Bookmark file or selected lines",onclick:move |_|{
                let lines=selection().map(crate::source::ordered);
                work.send("POST","workspace/bookmarks".into(),json!({"title":path,"repo":name,"file_path":path,"ref_name":revision,"commit_oid":(permalink_ref.len()==40 && permalink_ref.bytes().all(|b|b.is_ascii_hexdigit())).then_some(&permalink_ref),
                    "start_line":lines.map(|(a,_)|a),"end_line":lines.map(|(_,b)|b)}),"Bookmark saved");
            },Icon{name:"star".to_owned(),size:14}}
        }
        if open(){
            div{class:"ws ws-pop gbox",
                div{class:"ws-head ws-title",strong{"File evolution"}button{class:"gbtn sm",onclick:move |_|open.set(false),"Close"}}
                Evolution{repo,url}
            }
        }
    }
}

#[component]
fn Evolution(repo: String, url: String) -> Element {
    let data = match use_data(move || url.clone()) {
        Ok(d) => d,
        Err(v) => return v,
    };
    rsx! {
        if list(&data["entries"]).is_empty(){Empty{text:"No file history found."}}
        for r in list(&data["entries"]){
            a{class:"ws-row",href:format!("/{repo}/-/commit/{}",field(r,"oid")),
                div{strong{"{field(r,\"subject\")}"} small{"{field(r,\"path_at_commit\")} · {field(r,\"author\")}"}}
                small{"+{number(r,\"additions\")} −{number(r,\"deletions\")}"}
            }
        }
    }
}

#[component]
pub(in crate::web) fn Trace(repo: String, sha: String) -> Element {
    let mut open = use_signal(|| false);
    rsx! {section{class:"gbox ws",
        button{class:"ws-title ws-disclose",aria_expanded:open(),onclick:move |_|open.toggle(),
            if open(){"−"}else{"+"} " Builds, artifacts & deployments"
        }
        if open(){TraceDetails{repo,sha}}
    }}
}

#[component]
fn TraceDetails(repo: String, sha: String) -> Element {
    let work = use_context::<Work>();
    let mut log = use_signal(String::new);
    let url = repo_api(&repo, &format!("trace?rev={sha}"));
    let data = match use_data(move || url.clone()) {
        Ok(v) => v,
        Err(v) => return v,
    };
    let encoded = encode_segment(&repo);
    rsx! {
        h3{class:"ws-title","Cast · {field(&data,\"cast_status\").replace('_',\" \")}"}
        small{class:"ws-row","{field(&data,\"cast_detail\")}"}
        for check in list(&data["ci_statuses"]){
            div{class:"ws-row",div{strong{"{field(check,\"context\")}"} small{"{field(check,\"description\")}"}}small{"{field(check,\"state\")}"}}
        }
        for run in list(&data["cast_runs"]){
            {
                let rid=encode_segment(field(run,"id"));
                let rebuild=format!("cast/runs/{rid}/rebuild?repo={encoded}");
                rsx!{div{class:"ws-item",
                    div{class:"ws-head",strong{"{field(run,\"branch\")} · {field(run,\"status\")}"}
                        if !work.viewer.read().is_empty(){button{class:"gbtn sm",onclick:move |_|work.send("POST",rebuild.clone(),json!({}),"Rebuild requested"),"Rebuild"}}
                    }
                    for j in list(&run["jobs"]){
                        {let path=format!("cast/jobs/{}/log?repo={encoded}&run_id={rid}",encode_segment(field(j,"id")));
                        rsx!{div{class:"ws-row",
                            div{strong{"{field(j,\"name\")}"}small{"{field(j,\"system\")} · {field(j,\"status\")} {field(j,\"error\")}"}}
                            if !work.viewer.read().is_empty(){button{class:"gbtn sm",onclick:move |_|{
                                let path=path.clone();log.set("Loading log…".into());spawn(async move{
                                    match work.request("GET",&path,None).await{
                                        Ok(v)=>log.set(v["log"].as_str().filter(|s|!s.is_empty()).unwrap_or_else(||field(&v,"detail")).into()),Err(e)=>log.set(e)
                                    }
                                });
                            },"View log"}}
                        }}}
                    }
                    for f in list(&run["test_failures"]){p{"{field(f,\"name\")} · {field(f,\"message\")}"}}
                }}
            }
        }
        if !log().is_empty(){div{class:"ws-item",button{class:"gbtn sm",onclick:move |_|log.set(String::new()),"Hide log"}pre{"{log}"}}}
        h3{class:"ws-title","Bank · {field(&data,\"bank_status\").replace('_',\" \")}"}
        small{class:"ws-row","{field(&data,\"bank_detail\")}"}
        for item in list(&data["artifacts"]){
            if let Some(url)=item["url"].as_str().filter(|u|u.starts_with("https://")||u.starts_with("http://")){
                a{class:"ws-row",href:url,rel:"noopener noreferrer",target:"_blank",strong{"{field(item,\"name\")}"}small{"{field(item,\"version\")} · {field(item,\"platform\")}"}}
            }
        }
        h3{class:"ws-title","Deployments · {field(&data,\"deployments_status\").replace('_',\" \")}"}
        for d in list(&data["deployments"]){div{class:"ws-row",strong{"{field(d,\"environment\")}"}small{"{field(d,\"status\")}"}}}
        div{class:"ws-row",strong{"Radicle"}small{"{field(&data[\"radicle\"],\"detail\")} · {number(&data[\"radicle\"],\"peer_count\")} peers"}}
    }
}
