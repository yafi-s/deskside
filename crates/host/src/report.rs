//! A plain web page listing everything that happened, for the friend to keep.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use crate::fail::{Fail, Result};
use crate::feed::{Entry, Status};

pub fn write(dir: &Path, entries: &[Entry], changes: &[String]) -> Result<PathBuf> {
    std::fs::create_dir_all(dir).map_err(|e| Fail::io(dir, &e))?;
    let path = dir.join("What happened.html");
    std::fs::write(&path, page(entries, changes)).map_err(|e| Fail::io(&path, &e))?;
    Ok(path)
}

fn page(entries: &[Entry], changes: &[String]) -> String {
    let mut out = String::from(
        "<!doctype html><html lang=en><meta charset=utf-8><meta http-equiv=Content-Security-Policy content=\"default-src 'none'; style-src 'unsafe-inline'\">\
         <meta name=viewport content=\"width=device-width\"><title>What happened on this PC</title><style>\
         body{font:16px/1.55 'Segoe UI Variable Text','Segoe UI',system-ui,sans-serif;max-width:46rem;margin:3.5rem auto;padding:0 1.2rem;color:#f5f3ec;background:#1b1b1a}\
         h1,h2{font-family:Georgia,ui-serif,serif;font-weight:400;line-height:1.2}h1{font-size:2.4rem}h2{font-size:1.5rem;margin-top:2.6rem}ol,ul{padding:0;list-style:none}\
         li{padding:.6rem 0;border-top:1px solid #42413d}time{color:#b3b0a6;margin-right:.75rem;font-variant-numeric:tabular-nums}\
         pre{white-space:pre-wrap;overflow-wrap:anywhere;background:#30302e;padding:.6rem .8rem;border-radius:10px;font:13px/1.45 Consolas,monospace}\
         .bad{color:#f2a082}@media print{body{color:#000;background:#fff}pre{background:#eee}}</style><h1>What happened on this PC</h1>",
    );
    let _ = write!(out, "<h2>Files changed ({})</h2>", changes.len());
    if changes.is_empty() {
        out.push_str("<p>No files are changed. Anything Claude edited has been undone, or nothing was edited.</p>");
    } else {
        out.push_str("<ul>");
        for change in changes {
            let _ = write!(out, "<li>{}</li>", escape(change));
        }
        out.push_str("</ul>");
    }
    out.push_str("<h2>Everything, in order</h2><ol>");
    for entry in entries {
        let _ = write!(
            out,
            "<li><time>{}</time>{}",
            entry.time.format("%-I:%M:%S %p"),
            escape(&entry.title)
        );
        if entry.count > 1 {
            let _ = write!(out, " ({} times)", entry.count);
        }
        match &entry.status {
            Status::Done => {}
            Status::Declined => out.push_str(" <span class=bad>You said no.</span>"),
            Status::Failed(why) => {
                let _ = write!(out, " <span class=bad>Did not work: {}</span>", escape(why));
            }
            Status::Working | Status::Waiting | Status::Stopped => out.push_str(" <span class=bad>Stopped.</span>"),
        }
        if let Some(detail) = &entry.detail {
            let _ = write!(out, "<pre>{}</pre>", escape(detail));
        }
        out.push_str("</li>");
    }
    out.push_str("</ol></html>");
    out
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feed::Icon;

    #[test]
    fn nothing_in_the_page_can_run() {
        let entry = Entry {
            id: 1,
            time: chrono::Local::now(),
            icon: Icon::Command,
            title: "<script>alert(1)</script>".into(),
            detail: Some("</pre><img src=x onerror=alert(1)>".into()),
            status: Status::Failed("<b>".into()),
            count: 1,
        };
        let html = page(&[entry], &["<i>".into()]);
        assert!(!html.contains("<script>") && !html.contains("<img") && !html.contains("<b>") && !html.contains("<i>"));
    }
}
