use super::library::ConfirmRemove;
use super::*;
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Default)]
struct File {
    key: usize,
    name: String,
    language: String,
    content: String,
}

fn files(row: &Value) -> Vec<File> {
    let files = list(&row["files"]);
    if files.is_empty() {
        return vec![File::default()];
    }
    files
        .iter()
        .enumerate()
        .map(|(key, f)| File {
            key,
            name: field(f, "filename").into(),
            language: field(f, "language").into(),
            content: field(f, "content").into(),
        })
        .collect()
}

#[component]
pub(in crate::web) fn Snippets(user: String) -> Element {
    let mut editing = use_signal(|| Value::Null);
    let mut public = use_signal(|| false);
    let results = use_data(move || {
        if public() {
            "snippets".into()
        } else {
            format!("snippets?owner={}", encode_segment(&user))
        }
    });
    let id = field(&editing(), "id").to_owned();
    rsx! {
        div{class:"ws-grid ws-snippets",
            section{class:"gbox",
                div{class:"ws-title ws-head",
                    h3{"Snippets"}
                    div{class:"ws-tabs",for (flag,label) in [(false,"Mine"),(true,"Public")]{
                        button{class:if public()==flag{"fpill on"}else{"fpill"},aria_pressed:public()==flag,onclick:move |_|public.set(flag),"{label}"}
                    }}
                }
                match results{
                    Err(v)=>v,
                    Ok(items)=>{
                        let rows=list(&items).iter().filter(|v|!public()||v["visibility"]=="public").collect::<Vec<_>>();
                        rsx!{
                            if rows.is_empty(){Empty{text:"No snippets here yet."}}
                            for row in rows{
                                Card{key:"{field(row,\"id\")}",row:row.clone(),editing:Some(editing)}
                            }
                        }
                    }
                }
            }
            for key in [id]{Editor{key:"editor-{key}",item:editing(),on_save:move |visible:bool|{if !visible{public.set(false)}},on_close:move |_|editing.set(Value::Null)}}
        }
    }
}

#[component]
pub(in crate::web) fn SharedSnippet(id: String) -> Element {
    let data = match use_data(move || format!("snippets/{}", encode_segment(&id))) {
        Ok(v) => v,
        Err(v) => return v,
    };
    rsx! {div{class:"ws gbox",Card{row:data}}}
}

#[component]
fn Card(row: Value, editing: Option<Signal<Value>>) -> Element {
    let work = use_context::<Work>();
    let owner = field(&row, "owner");
    let id = field(&row, "id");
    let url = format!("/-/snippets/{}", encode_segment(id));
    let link = url.clone();
    let item = row.clone();
    let mine = owner == work.viewer.read().as_str();
    let total = list(&row["files"]).len();
    rsx! {article{class:"ws-item",
        div{class:"ws-head",
            div{a{href:url,strong{"{field(&row,\"title\")}"}} small{"{owner} · {field(&row,\"visibility\")} · {total} file" if total!=1{"s"}}}
            div{class:"ws-tabs",
                if row["visibility"]=="public"{
                    button{class:"gbtn sm",onclick:move |_|crate::web::reader::copy_link(&link,None,work.flash),"Copy link"}
                }
                if mine && let Some(mut target)=editing{
                    button{class:"gbtn sm",onclick:move |_|target.set(item.clone()),"Edit"}
                    if field(&target(),"id")!=id{ConfirmRemove{path:format!("snippets/{id}")}}
                }
            }
        }
        if !field(&row,"description").is_empty(){p{class:"ws-text","{field(&row,\"description\")}"}}
        for (i,file) in list(&row["files"]).iter().enumerate(){
            {
                let content=field(file,"content").to_owned();
                let name=field(file,"filename");
                let language=field(file,"language");
                rsx!{details{class:"ws-snippet",open:i==0||editing.is_none(),
                    summary{"{name}" if !language.is_empty(){small{" · {language}"}}}
                    pre{class:"ws-code","{field(file,\"content\")}"}
                    button{class:"gbtn sm",onclick:move |_|copy_with_feedback(&content,work.flash,"Copied snippet file"),"Copy file"}
                }}
            }
        }
    }}
}

#[component]
fn Editor(item: Value, on_save: EventHandler<bool>, on_close: EventHandler<()>) -> Element {
    let work = use_context::<Work>();
    let id = field(&item, "id").to_owned();
    let edit = !id.is_empty();
    let mut title = use_signal(|| field(&item, "title").to_owned());
    let mut description = use_signal(|| field(&item, "description").to_owned());
    let mut public = use_signal(|| item["visibility"] == "public");
    let mut entries = use_signal(|| files(&item));
    let mut serial = use_signal(|| entries.peek().len());
    let mut busy = use_signal(|| false);
    let count = entries.read().len();
    let mut names = BTreeSet::new();
    let invalid = entries.read().iter().any(|f| {
        let name = f.name.trim();
        name.is_empty()
            || name.starts_with('/')
            || name.contains("..")
            || !names.insert(name.to_owned())
    });
    let disabled = busy() || title.read().trim().is_empty() || invalid;
    rsx! {
        form{class:"gbox ws-editor",onsubmit:move |evt|{
            evt.prevent_default();
            if disabled || *busy.peek(){return}
            busy.set(true);
            let payload=json!({"title":title().trim(),"description":description(),"visibility":if public(){"public"}else{"private"},
                "files":entries.read().iter().map(|f|json!({"filename":f.name.trim(),"content":f.content,"language":(!f.language.trim().is_empty()).then_some(f.language.trim())})).collect::<Vec<_>>()});
            let (method,url)=if edit{("PATCH",format!("snippets/{id}"))}else{("POST","snippets".into())};
            spawn(async move{
                let ok=work.save(method,url,payload,"Snippet saved").await;
                busy.set(false);
                if ok{
                    on_save.call(public());
                    if edit{on_close.call(())}else{
                        title.set(String::new());description.set(String::new());public.set(false);entries.set(vec![File::default()]);
                    }
                }
            });
        },
            div{class:"ws-head",h3{if edit{"Edit snippet"}else{"New snippet"}}
                select{aria_label:"Snippet visibility",disabled:busy(),value:if public(){"public"}else{"private"},onchange:move |e|public.set(e.value()=="public"),
                    option{value:"private",selected:!public(),"Private"}
                    option{value:"public",selected:public(),"Public"}
                }
            }
            if public(){small{"Anyone can read these files. Don’t include secrets."}}
            input{required:true,autofocus:edit,disabled:busy(),placeholder:"Title",aria_label:"Snippet title",value:title(),oninput:move |e|title.set(e.value())}
            input{disabled:busy(),placeholder:"Description",aria_label:"Snippet description",value:description(),oninput:move |e|description.set(e.value())}
            for (i,file) in entries.read().iter().enumerate(){
                div{class:"ws-file",key:"file-{file.key}",
                    div{class:"ws-head",strong{"File {i+1}"}
                        if count>1{button{r#type:"button",class:"gbtn sm",disabled:busy(),onclick:move |_|{entries.write().remove(i);},"Remove file"}}
                    }
                    input{required:true,disabled:busy(),aria_label:"Filename {i+1}",placeholder:"Filename",value:file.name.clone(),oninput:move |e|entries.write()[i].name=e.value()}
                    input{disabled:busy(),aria_label:"Language {i+1}",placeholder:"Language (optional)",value:file.language.clone(),oninput:move |e|entries.write()[i].language=e.value()}
                    textarea{class:"ws-code",aria_label:"Code {i+1}",placeholder:"Code",rows:if count>1{"6"}else{"10"},disabled:busy(),value:file.content.clone(),oninput:move |e|entries.write()[i].content=e.value()}
                }
            }
            if invalid{small{"Give each file a unique relative name, without .."}}
            div{class:"ws-tabs",
                button{class:"gbtn primary",r#type:"submit",disabled,if edit{"Save changes"}else{"Save"}}
                button{class:"gbtn",r#type:"button",disabled:busy(),onclick:move |_|{
                    entries.write().push(File{key:serial(),..Default::default()});
                    *serial.write()+=1;
                },"Add file"}
                if edit{button{class:"gbtn ghost",r#type:"button",disabled:busy(),onclick:move |_|on_close.call(()),"Cancel"}}
            }
        }
    }
}
