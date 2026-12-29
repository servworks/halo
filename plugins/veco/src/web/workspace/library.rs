use super::*;

#[component]
pub(in crate::web) fn Library(user: String) -> Element {
    let mut tab = use_signal(|| "notes");
    let key = tab();
    rsx! {
        div{class:"stack",
                div{class:"ws-tabs",for (id,name) in [("notes","Notes"),("bookmarks","Bookmarks"),("saved-searches","Searches"),("collections","Collections")]{
                    button{class:if key==id{"fpill on"}else{"fpill"},onclick:move |_|tab.set(id),"{name}"}
                }}
            for kind in [key]{LibraryItems{key:"{kind}",kind:kind.to_owned(),user:user.clone()}}
        }
    }
}

fn bookmark_href(row: &Value) -> String {
    let repo = field(row, "repo_path");
    let sha = field(row, "commit_oid");
    if field(row, "file_path").is_empty() {
        return format!(
            "/{}/-/commit/{}",
            encode_path_segments(repo),
            encode_segment(sha)
        );
    }
    let lines = row["start_line"]
        .as_u64()
        .map(|n| (n as usize, row["end_line"].as_u64().unwrap_or(n) as usize));
    crate::source::permalink_path(repo, field(row, "repo_uuid"), sha, field(row, "file_path"))
        + &crate::source::anchor(lines)
}

#[component]
fn LibraryItems(kind: String, user: String) -> Element {
    let work = use_context::<Work>();
    let mut title = use_signal(String::new);
    let mut body = use_signal(String::new);
    let mut name = use_signal(String::new);
    let mut editing = use_signal(|| None::<String>);
    let mut results = use_signal(|| None::<Vec<crate::protocol::SearchHit>>);
    let endpoint = match kind.as_str() {
        "collections" => kind.clone(),
        _ => format!("workspace/{kind}"),
    };
    let url = if kind == "collections" {
        format!("{endpoint}?owner={}", encode_segment(&user))
    } else {
        endpoint.clone()
    };
    let data = use_data(move || url.clone());
    let label = match kind.as_str() {
        "notes" => "Private note",
        "saved-searches" => "Saved search",
        "collections" => "Collection",
        _ => "Bookmarks",
    };
    let save_path = endpoint.clone();
    let save_kind = kind.clone();
    rsx! {
        div{class:"ws-grid",
            div{class:"stack",
                section{class:"gbox",
                    h3{class:"ws-title","{label}"}
                    match data{
                        Err(v)=>v,
                        Ok(rows)=>rsx!{
                            if list(&rows).is_empty(){
                                Empty{text:if kind=="bookmarks"{"Bookmark a file from its source toolbar."}else{"Nothing saved here yet."}}
                            }
                            for row in list(&rows){
                                {
                                    let id=field(row,"id").to_owned();
                                    let delete_path=format!("{endpoint}/{id}");
                                    let heading=if kind=="saved-searches"{field(row,"name")}else{field(row,"title")}.to_owned();
                                    let item=row.clone();

                                    rsx!{article{class:"ws-item",key:"{id}",
                                        div{class:"ws-head",
                                            strong{"{heading}"}
                                            div{class:"inline-actions",
                                                if kind=="notes"{
                                                    button{class:"gbtn sm",onclick:move |_|{editing.set(Some(id.clone()));title.set(heading.clone());body.set(field(&item,"body").to_owned());},"Edit"}
                                                }else if kind=="saved-searches"{
                                                    button{class:"gbtn sm",onclick:move |_|{
                                                        let opts=crate::protocol::SearchOptions{query:field(&item,"query").into(),repo:item["repo_filter"].as_str().map(String::from),commits:item["commits"]==true,regex:item["regex"]==true,limit:Some(100)};
                                                        spawn(async move{
                                                            let mut st=VecoStore::default();
                                                            let client=work.client.peek().clone();
                                                            match st.search_with(&client,&opts).await{Ok(hits)=>results.set(Some(hits)),Err(e)=>work.flash.call(Flash::error(e.message))}
                                                        });
                                                    },"Run"}
                                                }
                                                ConfirmRemove{path:delete_path}
                                            }
                                        }
                                        if kind=="notes"{p{class:"ws-text","{field(row,\"body\")}"}}
                                        if kind=="saved-searches"{code{"{field(row,\"query\")}"}}
                                        if kind=="collections"{Collection{item:row.clone()}}
                                        if kind=="bookmarks"{
                                            a{href:bookmark_href(row),"{field(row,\"repo_path\")} / {field(row,\"file_path\")}"}
                                        }

                                    }}
                                }
                            }
                        }
                    }
                }
                if let Some(hits)=results(){
                    section{class:"gbox",h3{class:"ws-title","Results · {hits.len()}"}
                        for hit in hits{
                            a{class:"ws-row",href:format!("{}#L{}",crate::source::blob_path(&hit.repo,if hit.commit_oid.is_empty(){"HEAD"}else{&hit.commit_oid},&hit.path),hit.line_no),
                                div{small{"{hit.repo}/{hit.path}:{hit.line_no}"} code{"{hit.snippet}"}}
                            }
                        }
                    }
                }
            }
            if kind!="bookmarks"{
                form{class:"gbox ws-editor",onsubmit:move |evt|{
                    evt.prevent_default();
                    let payload=match save_kind.as_str(){

                        "collections"=>json!({"title":title(),"slug":name(),"description":body(),"public":false}),
                        "saved-searches"=>json!({"name":title(),"query":body()}),
                        _=>json!({"title":title(),"body":body(),"id":editing()})
                    };
                    let url=save_path.clone();
                    spawn(async move{if work.save("POST",url,payload,"Saved").await{
                        editing.set(None);title.set(String::new());name.set(String::new());body.set(String::new());
                    }});
                },
                    strong{if editing().is_some(){"Edit note"}else{"New · {label}"}}
                    input{required:true,placeholder:"Title",value:title(),oninput:move|e|title.set(e.value())}
                    if kind=="collections"{
                        input{required:true,placeholder:"Slug, e.g. build-tools",value:name(),oninput:move |e|name.set(e.value())}
                    }
                    textarea{required:kind!="collections",rows:"5",placeholder:match kind.as_str(){"saved-searches"=>"Code search query","collections"=>"Description",_=>"Note"},value:body(),oninput:move |e|body.set(e.value())}
                    button{class:"gbtn primary",r#type:"submit","Save"}
                }
            }
        }
    }
}

#[component]
pub(super) fn ConfirmRemove(path: String) -> Element {
    let work = use_context::<Work>();
    let mut confirm = use_signal(|| false);
    rsx! {button{class:"gbtn sm ghost",onblur:move |_|confirm.set(false),onclick:move |_|{
        if confirm(){work.send("DELETE",path.clone(),json!({}),"Removed");}
        else{confirm.set(true);}
    },if confirm(){"Confirm deletion"}else{"Delete"}}}
}

#[component]
fn Collection(item: Value) -> Element {
    let work = use_context::<Work>();
    let mut repo = use_signal(String::new);
    let url = format!("collections/{}/repos", field(&item, "id"));
    let add = url.clone();
    rsx! {
        for r in list(&item["repos"]){
            {
                let path=field(r,"path").to_owned();
                let remove=url.clone();
                rsx!{div{class:"ws-row",
                    a{href:"/{path}","{path}"}
                    button{class:"gbtn sm",onclick:move |_|work.send("DELETE",remove.clone(),json!({"repo":path}),"Removed"),"Remove"}
                }}
            }
        }
        form{class:"ws-form",onsubmit:move|e|{e.prevent_default();work.send("POST",add.clone(),json!({"repo":repo()}),"Added to collection");repo.set(String::new());},
            input{required:true,list:"ws-repos",placeholder:"Repository",value:repo(),oninput:move|e|repo.set(e.value())}
            button{class:"gbtn sm",r#type:"submit","Add"}
        }
    }
}
