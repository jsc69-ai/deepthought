//! Hintergrund-Worker für HuggingFace.

use super::*;

fn hf_client(token: Option<String>) -> Result<HfClient<RealHfHttp>, String> {
    Ok(HfClient::new(RealHfHttp::new()?, token))
}

pub(in crate::tui) fn spawn_hf_search(
    sender: Sender<WorkerEvent>,
    seq: u64,
    query: String,
    token: Option<String>,
) -> Result<(), String> {
    spawn_worker("hf-search", "HuggingFace-Suche", move || {
        let _ = sender.send(WorkerEvent::HostMemory(sample_host_memory()));
        let result = hf_client(token).and_then(|client| client.search(&query));
        let _ = sender.send(WorkerEvent::HfSearch { seq, result });
    })
}

pub(in crate::tui) fn spawn_hf_repo(
    sender: Sender<WorkerEvent>,
    seq: u64,
    repo: String,
    context_length: Option<u64>,
    token: Option<String>,
) -> Result<(), String> {
    spawn_worker("hf-repo", "Repository-Abfrage", move || {
        // Der verfügbare RAM kann sich seit der Suche geändert haben.
        let _ = sender.send(WorkerEvent::HostMemory(sample_host_memory()));
        let result = hf_client(token).and_then(|client| client.list_repo(&repo, context_length));
        let _ = sender.send(WorkerEvent::HfRepo { seq, result });
    })
}

pub(in crate::tui) fn spawn_hf_prepare(
    sender: Sender<WorkerEvent>,
    seq: u64,
    repo: String,
    first_file: String,
    hf_default: Option<u64>,
    token: Option<String>,
) -> Result<(), String> {
    spawn_worker("hf-prepare", "Metadatenabfrage", move || {
        let result = hf_client(token)
            .map(|client| client.resolve_context_length(&repo, &first_file, hf_default));
        let _ = sender.send(WorkerEvent::HfPrepared { seq, result });
    })
}

pub(in crate::tui) fn spawn_hf_download(
    sender: Sender<WorkerEvent>,
    seq: u64,
    plan: DownloadPlan,
    cancel: Arc<AtomicBool>,
    token: Option<String>,
) -> Result<(), String> {
    spawn_worker("hf-download", "Download", move || {
        let result = (|| {
            let client = hf_client(token).map_err(|message| DownloadError {
                phase: HfPhase::Preflight,
                message,
            })?;
            let mut progress = |progress: DownloadProgress| {
                let _ = sender.send(WorkerEvent::HfProgress { seq, progress });
            };
            client.download_model(&plan, &cancel, &mut progress)
        })();
        let _ = sender.send(WorkerEvent::HfFinished { seq, result });
    })
}
