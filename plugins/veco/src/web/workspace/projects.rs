use super::*;
use std::collections::BTreeSet;

#[component]
pub(in crate::web) fn Projects(repos: Vec<String>) -> Element {
    let work = use_context::<Work>();
    let mut selected = use_signal(BTreeSet::<String>::new);
    let mut filter = use_signal(String::new);
    let mut action = use_signal(|| "compare".to_string());
    let mut tag = use_signal(String::new);
    let mut data = use_signal(|| Value::Null);
    let mut busy = use_signal(|| false);
    let mut query = use_signal(String::new);
    let mut symbols = use_signal(|| None::<Value>);
    let template = use_data(|| "templates".into());
    let preview = data()["dry_run"] == true;
    let blocked = busy()
        || selected.read().is_empty()
        || (action().ends_with("topic") && tag().trim().is_empty());
    let execute = move |_| {
        if blocked {
            return;
        }
        let compare = action() == "compare";
        let url = if compare {
            "repos/compare"
        } else {
            "repos/bulk"
        };
        let body = if compare {
            json!({"repos":selected()})
        } else {
            json!({"repos":selected(),"action":{"action":action(),"topic":tag()},"dry_run":!preview})
        };
        busy.set(true);
        spawn(async move {
            match work.request("POST", url, Some(body)).await {
                Ok(response) => data.set(response),
                Err(message) => work.flash.call(Flash::error(message)),
            }
            busy.set(false);
        });
    };
    rsx! {
        div{class:"ws-grid",
            div{class:"stack",
                section{class:"gbox",
                    h3{class:"ws-title","Compare & manage · {selected.read().len()} selected"}
                    div{class:"ws-form",
                        input{r#type:"search",placeholder:"Filter by name or folder",value:filter(),oninput:move|e|filter.set(e.value())}
                        select{aria_label:"Project action",disabled:busy(),onchange:move|e|{data.set(Value::Null);action.set(e.value())},
                            for (key,label) in [("compare","Compare"),("add_topic","Add topic"),("remove_topic","Remove topic"),("archive","Archive"),("unarchive","Unarchive")]{
                                option{value:key,"{label}"}
                            }
                        }
                        if action().ends_with("topic"){
                            input{disabled:busy(),placeholder:"Topic",value:tag(),oninput:move|e|{data.set(Value::Null);tag.set(e.value())}}
                        }
                        button{class:"gbtn sm primary",disabled:blocked,onclick:execute,
                            if busy(){"Working…"}else if action()=="compare"{"Compare"}else if preview{"Apply preview"}else{"Preview"}
                        }
                    }
                    div{class:"ws-scroll",
                        for repo in repos.iter().filter(|r|r.to_lowercase().contains(&filter().to_lowercase())){
                            {
                                let key=repo.clone();
                                rsx!{label{class:"ws-row",key:"{repo}",
                                    span{"{repo}"}
                                    input{r#type:"checkbox",disabled:busy(),checked:selected.read().contains(repo),onchange:move |e|{
                                        data.set(Value::Null);
                                        if e.checked(){selected.write().insert(key.clone());}else{selected.write().remove(&key);}
                                    }}
                                }}
                            }
                        }
                    }
                }
                if !data().is_null(){
                    section{class:"gbox",
                        h3{class:"ws-title",if preview{"Preview · no changes yet"}else{"Results"}}
                        for r in list(&data()){
                            a{class:"ws-row",href:repo_url(r),
                                div{strong{"{field(r,\"repo_path\")}"} small{"{field(r,\"default_branch\")} · {number(r,\"tag_count\")} tags · {field(r,\"latest_ci_state\")}"}}
                                small{"{number(r,\"open_issues\")} issues · {number(r,\"open_patches\")} patches"}
                            }
                        }
                        for r in list(&data()["results"]){
                            div{class:"ws-row",strong{"{field(r,\"repo_path\")}"}small{"{field(r,\"reason\")}"}}
                        }
                    }
                }
            }
            div{class:"stack",
                section{class:"gbox",
                    h3{class:"ws-title","Find a symbol"}
                    form{class:"ws-form",onsubmit:move |e|{e.prevent_default();let url=format!("intel/symbols?q={}",encode_segment(&query()));spawn(async move{
                        match work.request("GET",&url,None).await{Ok(v)=>symbols.set(Some(v)),Err(e)=>work.flash.call(Flash::error(e))}
                    });},
                        input{required:true,placeholder:"Function, type, heading…",value:query(),oninput:move|e|query.set(e.value())}
                        button{r#type:"submit",class:"gbtn sm","Search"}
                    }
                    if let Some(hits)=symbols(){
                        if list(&hits).is_empty(){Empty{text:"No matching symbols."}}
                        for hit in list(&hits){
                            a{class:"ws-row",href:format!("{}#L{}",crate::source::blob_path(field(hit,"repo_path"),"HEAD",field(hit,"file_path")),number(hit,"line")),
                                div{strong{"{field(hit,\"name\")}"} small{"{field(hit,\"repo_path\")}/{field(hit,\"file_path\")}:{number(hit,\"line\")}"}}
                            }
                        }
                    }
                }
                section{class:"gbox",h3{class:"ws-title","Templates"}
                    match template{Err(v)=>v,Ok(v)=>rsx!{
                        if list(&v).is_empty(){Empty{text:"No repository templates available."}}
                        for t in list(&v){
                            TemplateCard{key:"{field(t,\"path\")}",item:t.clone()}
                        }
                    }}
                }
            }
        }
    }
}

#[component]
pub(in crate::web) fn TemplateToggle(repo: String, enabled: bool) -> Element {
    let mut work = use_context::<Work>();
    let mut busy = use_signal(|| false);
    rsx! {div{class:"ws ws-head",
        div{strong{"Template repository"} small{"Let readers start new repositories from these files."}}
        button{class:"gbtn sm",disabled:busy(),aria_pressed:enabled,onclick:move |_|{
            let path=repo.clone();
            busy.set(true);
            spawn(async move{
                let ok=work.save("POST",repo_api(&path,"template"),json!({"is_template":!enabled}),"Template settings saved").await;
                if ok{
                    let mut store=work.store.write();
                    if let Some(active)=store.active_repo.as_mut().filter(|r|r.full_name==path){active.is_template = !enabled}
                    if let crate::state::LoadState::Ready(overview)=&mut store.overview
                        && let Some(row)=overview.repos.iter_mut().find(|r|r.full_name==path){row.is_template = !enabled}
                }
                busy.set(false);
            });
        },if enabled{"Remove template status"}else{"Mark as template"}}
    }}
}

#[component]
fn TemplateCard(item: Value) -> Element {
    let mut work = use_context::<Work>();
    let path = field(&item, "path").to_owned();
    let source = path.clone();
    let mut editing = use_signal(|| false);
    let mut busy = use_signal(|| false);
    let mut owner = use_signal(|| work.viewer.peek().clone());
    let mut name = use_signal(String::new);
    let mut desc = use_signal(String::new);
    let mut branch = use_signal(|| field(&item, "default_branch").to_owned());
    let mut private = use_signal(|| item["private"] == true);
    let disabled = busy() || owner.read().trim().is_empty() || name.read().trim().is_empty();
    rsx! {article{class:"ws-item",
        div{class:"ws-head",
            div{a{href:"/{path}",strong{"{path}"}} small{"{field(&item,\"description\")}"}}
            button{class:"gbtn sm",disabled:busy(),aria_expanded:editing(),onclick:move |_|editing.toggle(),if editing(){"Cancel"}else{"Use template"}}
        }
        if editing(){
            form{class:"ws-editor",onsubmit:move |evt|{
                evt.prevent_default();
                if disabled||*busy.peek(){return}
                busy.set(true);
                let req=crate::protocol::CreateRepoReq{
                    owner:owner().trim().trim_matches('/').into(),name:name().trim().into(),container_path:None,description:desc(),private:private(),
                    template:Some(source.clone()),default_branch:Some(branch().trim().into()).filter(|s:&String|!s.is_empty())
                };
                spawn(async move {
                    let mut st=work.store.peek().clone();
                    let client=work.client.peek().clone();
                    let full=format!("{}/{}",req.owner,req.name);
                    match st.create_repo(&client,req).await{
                        Ok(res)=>{
                            work.store.write().overview=st.overview;
                            work.flash.call(Flash::success(res.message));
                            crate::web::explore::open_repo_action(full,RepoTab::Code,client,work.store);
                        }
                        Err(e)=>work.flash.call(Flash::error(e.message))
                    }
                    busy.set(false);
                });
            },
                label{"Owner / folder" input{required:true,aria_label:"Owner / folder",placeholder:"owner/tools",value:owner(),oninput:move|e|owner.set(e.value())}}
                label{"Repository name" input{required:true,aria_label:"Repository name",placeholder:"Repository name",value:name(),oninput:move |e|name.set(e.value())}}
                input{aria_label:"Description",placeholder:"Description",value:desc(),oninput:move |e|desc.set(e.value())}
                label{"Default branch" input{aria_label:"Default branch",placeholder:"Default branch",value:branch(),oninput:move |e|branch.set(e.value())}}
                label{class:"ws-tabs",input{r#type:"checkbox",checked:private(),onchange:move|e|private.set(e.checked())}"Private repository"}
                button{r#type:"submit",class:"gbtn primary",disabled,"Create from template"}
            }
        }
    }}
}
