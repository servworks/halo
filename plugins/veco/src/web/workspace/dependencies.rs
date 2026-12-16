use super::*;
use std::collections::BTreeMap;

type Groups = BTreeMap<(bool, String), Vec<Value>>;

fn neighbors(graph: &Value, focus: &str, query: &str, local: bool) -> [Groups; 2] {
    let mut groups = [Groups::new(), Groups::new()];
    let query = query.trim().to_lowercase();
    for edge in list(&graph["edges"]) {
        let from = field(edge, "from_repo");
        let target = field(edge, "target_repo");
        let internal = !target.is_empty();
        if local && !internal {
            continue;
        }
        let (side, label) = if target == focus {
            (0, from)
        } else if from == focus {
            (
                1,
                if internal {
                    target
                } else {
                    field(edge, "package")
                },
            )
        } else {
            continue;
        };
        if !query.is_empty()
            && ![
                label,
                field(edge, "package"),
                field(edge, "ecosystem"),
                field(edge, "manifest"),
            ]
            .iter()
            .any(|term| term.to_lowercase().contains(&query))
        {
            continue;
        }
        groups[side]
            .entry((!internal, label.into()))
            .or_default()
            .push(edge.clone());
    }
    groups
}

#[component]
pub(super) fn DependencyGraph(repo: String) -> Element {
    let mut focus = use_signal(|| repo.clone());
    let mut query = use_signal(String::new);
    let mut local = use_signal(|| false);
    let select = use_callback(move |next: String| {
        focus.set(next);
        query.set(String::new());
    });
    let graph = match use_data(|| "intel/deps".into()) {
        Ok(v) => v,
        Err(view) => return view,
    };
    let current = focus();
    let [incoming, outgoing] = neighbors(&graph, &current, &query(), local());
    let node = list(&graph["nodes"])
        .iter()
        .find(|r| r["repo_path"] == current);
    let key = format!("{current}-{}-{}", query(), local());
    rsx! {section{class:"gbox ws",
        div{class:"ws-title ws-head",
            h3{"Dependencies"}
            div{class:"ws-tabs",
                input{r#type:"search",aria_label:"Filter dependencies",placeholder:"Filter graph",value:query(),oninput:move|e|query.set(e.value())}
                button{class:if local(){"fpill on"}else{"fpill"},aria_pressed:local(),onclick:move |_|local.toggle(),"Internal only"}
                if repo!=current{button{class:"gbtn sm",onclick:move |_|select.call(repo.clone()),"Reset focus"}}
            }
        }
        for state in [key]{
            div{class:"ws-map",key:"{state}",
                Neighbors{title:"Used by",groups:incoming.clone(),select}
                div{class:"ws-focus",class:if !incoming.is_empty(){"has-users"},class:if !outgoing.is_empty(){"has-deps"},
                    small{"Selected repository"}
                    strong{"{current}"}
                    if let Some(node)=node{
                        for manifest in list(&node["manifests"]){code{"{manifest.as_str().unwrap_or_default()}"}}
                    }
                    a{class:"gbtn sm",href:"/{current}","Open repository"}
                }
                Neighbors{title:"Depends on",groups:outgoing.clone(),select}
            }
        }
    }}
}

#[test]
fn graph_follows_only_resolved_edges() {
    let graph = json!({"edges":[
        {"from_repo":"team/app","target_repo":"team/lib","package":"lib"},
        {"from_repo":"team/lib","package":"other","ecosystem":"cargo"},
        {"from_repo":"team/app","package":"team/lib"}
    ]});
    let [users, deps] = neighbors(&graph, "team/lib", "", false);
    assert_eq!(users[&(false, "team/app".into())].len(), 1);
    assert_eq!(deps.len(), 1);
    assert!(neighbors(&graph, "team/lib", "", true)[1].is_empty());
    assert_eq!(neighbors(&graph, "team/lib", "CARGO", false)[1].len(), 1);
    assert!(neighbors(&graph, "team/lib", "unknown", false)[0].is_empty());
}

#[component]
fn Neighbors(title: String, groups: Groups, select: EventHandler<String>) -> Element {
    let mut limit = use_signal(|| 10usize);
    rsx! {div{class:"ws-branch",
        h4{"{title} · {groups.len()}"}
        if groups.is_empty(){small{"None found"}}
        for ((external,name),edges) in groups.iter().take(limit()){
            div{class:"ws-node",
                if *external{strong{"{name}"}}else{
                    {let path=name.clone();rsx!{
                        button{class:"gbtn sm",title:"Focus on {name}",onclick:move |_|select.call(path.clone()),"{name}"}
                    }}
                }
                details{
                    summary{"{field(&edges[0],\"ecosystem\")} · {edges.len()} declaration" if edges.len()!=1{"s"}}
                    for edge in edges{
                        div{code{"{field(edge,\"package\")}"} small{"{field(edge,\"manifest\")} · {field(edge,\"section\")}"}}
                    }
                }
            }
        }
        if groups.len()>limit(){button{class:"gbtn sm",onclick:move |_|*limit.write()+=10,"Show more"}}
    }}
}
