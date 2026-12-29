use super::*;

#[component]
pub(in crate::web) fn Discovery(user: String) -> Element {
    let work = use_context::<Work>();
    let mut topic = use_signal(String::new);
    let mut name = use_signal(String::new);
    let mut org = use_signal(|| false);
    let follows = use_data(move || format!("users/{}/follows", encode_segment(&user)));
    let trending = use_data(|| "discover/trending".into());
    rsx! {
        div{class:"ws-grid",
            section{class:"gbox",
                h3{class:"ws-title","Trending"}
                match trending{
                    Err(view)=>view,
                    Ok(data)=>rsx!{
                        div{class:"ws-form",for t in list(&data["topics"]).iter().take(12){
                            {
                                let key=field(t,"topic").to_owned();
                                rsx!{button{class:if topic()==key{"fpill on"}else{"fpill"},onclick:move |_|topic.set(if topic()==key{String::new()}else{key.clone()}),"{key} · {number(t,\"repo_count\")}"}}
                            }
                        }}
                        if list(&data["repos"]).is_empty(){Empty{text:"No public activity yet."}}
                        for r in list(&data["repos"]).iter().filter(|r|topic().is_empty()||list(&r["topics"]).iter().any(|t|t==&topic())){
                            a{class:"ws-row",href:format!("/{}",field(r,"path")),
                                div{strong{"{field(r,\"path\")}"} small{"{field(r,\"description\")}"}}
                                small{"{number(r,\"recent_commits\")} commits · {number(r,\"stars_count\")} stars"}
                            }
                        }
                    }
                }
            }
            section{class:"gbox",
                h3{class:"ws-title","Following"}
                form{class:"ws-form",onsubmit:move |e|{e.prevent_default();
                    let kind=if org(){"org"}else{"user"};
                    work.send("POST",format!("follow/{kind}/{}",encode_segment(&name())),json!({}),"Following");
                },
                    select{aria_label:"Account type",onchange:move|e|org.set(e.value()=="org"),option{value:"user","User"}option{value:"org","Organization"}}
                    input{required:true,placeholder:"Account name",value:name(),oninput:move |e|name.set(e.value())}
                    button{class:"gbtn sm",r#type:"submit","Follow"}
                }
                match follows{Err(v)=>v,Ok(v)=>rsx!{
                    for f in list(&v["following"]){
                        {
                            let who=field(f,"target");
                            let kind=field(f,"target_kind");
                            let url=format!("follow/{kind}/{}",encode_segment(who));
                            rsx!{div{class:"ws-row",
                                a{href:if kind=="org"{format!("/org/{who}")}else{format!("/u/{who}")},"{who}"}
                                button{class:"gbtn sm",onclick:move |_|work.send("DELETE",url.clone(),json!({}),"Unfollowed"),"Unfollow"}
                            }}
                        }
                    }
                }}
            }
        }
    }
}

#[component]
pub(in crate::web) fn ContributionProfile(user: String) -> Element {
    let work = use_context::<Work>();
    let mut note = use_signal(String::new);
    let mut linking = use_signal(|| false);
    let path = format!("users/{}/profile?public_only=true", encode_segment(&user));
    let data = match use_data(move || path.clone()) {
        Ok(v) => v,
        Err(view) => return view,
    };
    let who = user.clone();

    rsx! {
        section{class:"gbox ws",
            h3{class:"ws-title","Contributions · 90 days"}
            div{class:"ws-item",
                p{"{field(&data[\"user\"],\"bio\")}"}
                small{"{number(&data,\"followers_count\")} followers · {number(&data,\"following_count\")} following"}
                if data["gate_linked"]==true{small{"Gate identity linked"}}
                else if data["gate_linked"]==false && user==*work.viewer.read(){
                    if data["can_link_gate"]==true{
                        div{class:"ws-tabs",button{class:"gbtn sm",disabled:linking(),onclick:move |_|{
                            linking.set(true);
                            spawn(async move{work.save("POST","workspace/link-gate".into(),json!({}),"Gate identity linked").await;linking.set(false);});
                        },"Link Gate identity"} small{"Use your current sign-in for {user}."}}
                    }else{small{"Sign in through Gate to link your identity."}}
                }
                div{class:"ws-tabs",for key in ["commits","issues","patches","reviews"]{span{class:"fpill","{number(&data[\"summary\"],key)} {key}"}}}
                div{class:"ws-tabs",for badge in list(&data["badges"]){
                    span{class:"fpill",title:field(badge,"description"),"{field(badge,\"label\")}"}
                }}
            }
            if !work.viewer.read().is_empty() && user!=*work.viewer.read(){
                form{class:"ws-form",onsubmit:move |e|{e.prevent_default();work.send("POST","endorsements".into(),json!({"to_user":who,"note":note()}),"Endorsed");},
                    ProfileFollow{user:user.clone()}
                    input{placeholder:"Recognition note",value:note(),oninput:move|e|note.set(e.value())}
                    button{r#type:"submit",class:"gbtn sm","Vouch"}
                }
            }
            for b in list(&data["endorsements"]){
                div{class:"ws-row",small{"{field(b,\"from_user\")} · {field(b,\"note\")}"}
                    if field(b,"from_user")==work.viewer.read().as_str(){
                        {let url=format!("endorsements/{}",field(b,"id"));rsx!{button{class:"gbtn sm",onclick:move |_|work.send("DELETE",url.clone(),json!({}),"Revoked"),"Revoke"}}}
                    }
                }
            }
            for event in list(&data["timeline"]).iter().take(40){
                a{class:"ws-row",href:target(event),div{small{"{field(event,\"repo_path\")} · {field(event,\"kind\")}"}strong{"{field(event,\"title\")}"}}small{"{ago(event,\"timestamp\")}"}}
            }
        }
    }
}

#[component]
fn ProfileFollow(user: String) -> Element {
    let work = use_context::<Work>();
    let rows =
        match use_data(move || format!("users/{}/follows", encode_segment(&work.viewer.read()))) {
            Ok(v) => v,
            Err(v) => return v,
        };
    let active = list(&rows["following"])
        .iter()
        .any(|r| r["target_kind"] == "user" && r["target"] == user);
    let path = format!("follow/user/{}", encode_segment(&user));
    rsx! {button{r#type:"button",class:"gbtn sm",onclick:move |_|work.send(if active{"DELETE"}else{"POST"},path.clone(),json!({}),if active{"Unfollowed"}else{"Following"}),if active{"Unfollow"}else{"Follow"}}}
}
