//! Contract test against a real Paperless-ngx (ADR 0013). Ignored by default; run it
//! with `scripts/contract-test.sh`, which starts the server and sets the variables.
#![allow(missing_docs)]

use std::time::Duration;

use wendeblatt_core::Secret;
use wendeblatt_core::config::ServerConfig;
use wendeblatt_paperless::{ClientOptions, PaperlessClient, PollOptions, TaskDone, UploadMeta};

fn minimal_pdf(marker: &str) -> Vec<u8> {
    // A one-page PDF with text, unique per run so it is never a duplicate.
    let content = format!("BT /F1 24 Tf 72 700 Td ({marker}) Tj ET");
    let objs = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R \
         /Resources << /Font << /F1 5 0 R >> >> >>"
            .to_string(),
        format!(
            "<< /Length {} >>\nstream\n{content}\nendstream",
            content.len()
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
    ];
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n{o}\nendobj\n", i + 1).bytes());
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).bytes());
    for off in offsets {
        out.extend(format!("{off:010} 00000 n \n").bytes());
    }
    out.extend(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objs.len() + 1
        )
        .bytes(),
    );
    out
}

#[test]
#[ignore = "needs a real Paperless-ngx: run scripts/contract-test.sh"]
fn upload_and_task_against_a_real_paperless() {
    let url = std::env::var("PAPERLESS_CONTRACT_URL").expect("PAPERLESS_CONTRACT_URL");
    let token = std::env::var("PAPERLESS_CONTRACT_TOKEN").expect("PAPERLESS_CONTRACT_TOKEN");
    let server = ServerConfig {
        name: "contract".into(),
        url,
        ca_file: None,
        allow_insecure_http: true,
    };
    let client =
        PaperlessClient::new(&server, Some(Secret::new(&token)), ClientOptions::default()).unwrap();
    let info = client.test_connection().expect("connection test");
    println!("server: {info:?}");

    let dir = tempfile::tempdir().unwrap();
    let marker = format!(
        "wendeblatt contract {}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let path = dir.path().join("doc.pdf");
    std::fs::write(&path, minimal_pdf(&marker)).unwrap();
    let meta = UploadMeta {
        title: Some("Wendeblatt contract test".into()),
        ..UploadMeta::default()
    };
    let task = client.upload(&path, &meta).expect("upload");
    println!("task: {task}");
    let done = client
        .wait_for_task(
            &task,
            &PollOptions {
                timeout: Duration::from_secs(240),
                initial: Duration::from_secs(1),
                max_interval: Duration::from_secs(5),
            },
        )
        .expect("task succeeds");
    println!("document: {:?}", done.document_id);
    assert!(done.document_id.is_some());

    // The same bytes again are a duplicate (exit 36 path) or are consumed with a
    // warning on 3.x; both are acceptable, a hard error is not.
    let again = client.upload(&path, &meta).expect("second upload accepted");
    let outcome = client.wait_for_task(
        &again,
        &PollOptions {
            timeout: Duration::from_secs(240),
            initial: Duration::from_secs(1),
            max_interval: Duration::from_secs(5),
        },
    );
    println!("second upload: {outcome:?}");
    if let Ok(TaskDone {
        document_id: Some(id),
    }) = &outcome
    {
        // 3.x: the stored duplicate lists the original; 2.x never gets here.
        println!("duplicates of {id}: {:?}", client.duplicates_of(*id));
    }
}
