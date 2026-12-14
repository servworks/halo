//! Quick copyable CLI snippets (`silo`, `aws`, `rclone`) pre-filled for the active bucket, prefix, or object.

use dioxus::prelude::*;
use halo_plugin::kit::{CopyButton, Icon};

#[component]
pub fn CliSnippetsPopover(
    endpoint: String,
    #[props(default)] bucket: Option<String>,
    #[props(default)] prefix: Option<String>,
    #[props(default)] object_key: Option<String>,
) -> Element {
    let mut tab = use_signal(|| "silo");
    let ep = endpoint.trim_end_matches('/');

    let (silo_cmd, aws_cmd, rclone_cmd) = match (bucket.as_deref(), object_key.as_deref()) {
        (Some(b), Some(k)) => (
            format!(
                "# download\nsilo cp {b}/{k} ./\n# presigned URL (1h)\nsilo presign {b}/{k} --ttl 1h"
            ),
            format!(
                "aws --endpoint-url {ep} s3 cp s3://{b}/{k} ./\naws --endpoint-url {ep} s3 presign s3://{b}/{k} --expires-in 3600"
            ),
            format!("rclone copy silo:{b}/{k} ./"),
        ),
        (Some(b), None) => {
            let p = prefix.as_deref().unwrap_or("");
            (
                format!(
                    "# list prefix\nsilo ls {b}/{p}\n# upload file\nsilo cp ./file.bin {b}/{p}"
                ),
                format!(
                    "aws --endpoint-url {ep} s3 ls s3://{b}/{p}\naws --endpoint-url {ep} s3 cp ./file.bin s3://{b}/{p}"
                ),
                format!("rclone ls silo:{b}/{p}\nrclone sync ./dir silo:{b}/{p}"),
            )
        }
        (None, _) => (
            "silo ls\nsilo mb my-bucket".to_owned(),
            format!("aws --endpoint-url {ep} s3 ls\naws --endpoint-url {ep} s3 mb s3://my-bucket"),
            "rclone lsd silo:".to_owned(),
        ),
    };

    let active_cmd = match tab() {
        "aws" => aws_cmd,
        "rclone" => rclone_cmd,
        _ => silo_cmd,
    };

    rsx! {
        details { class: "reveal ghost cli-popover",
            summary {
                Icon { name: "terminal".to_owned(), size: 15 }
                "CLI snippets"
            }
            div { class: "panel cli-panel",
                div { class: "cli-head",
                    div { class: "seg",
                        button {
                            r#type: "button",
                            class: if tab() == "silo" { "on" } else { "" },
                            onclick: move |_| tab.set("silo"),
                            "silo"
                        }
                        button {
                            r#type: "button",
                            class: if tab() == "aws" { "on" } else { "" },
                            onclick: move |_| tab.set("aws"),
                            "aws"
                        }
                        button {
                            r#type: "button",
                            class: if tab() == "rclone" { "on" } else { "" },
                            onclick: move |_| tab.set("rclone"),
                            "rclone"
                        }
                    }
                    CopyButton { text: active_cmd.clone(), title: "Copy CLI command".to_owned() }
                }
                pre { class: "cli-code", "{active_cmd}" }
            }
        }
    }
}
