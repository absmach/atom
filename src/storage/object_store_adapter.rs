//! [`BlobStore`] over the [`object_store`] crate: the local filesystem, and
//! with the `storage-s3`/`storage-gcs`/`storage-azure` features S3 and
//! S3-compatible stores, Google Cloud Storage and Azure Blob.
//!
//! Nothing from `object_store` leaves this module. Its settings are read here
//! from `ATOM_STORAGE_*` variables, after the provider's own standard
//! environment (`AWS_*`, `GOOGLE_*`, `AZURE_*`), so instance roles and
//! workload identity work without Atom-specific configuration.

use std::{ops::Range, sync::Arc};

use async_trait::async_trait;
use bytes::{Bytes, BytesMut};
use futures_util::{stream::FuturesUnordered, StreamExt, TryStreamExt};
use object_store::{
    path::Path, GetOptions, GetRange, MultipartUpload, ObjectStore, ObjectStoreExt, PutPayload,
};

use super::{BlobError, BlobKey, BlobMeta, BlobStore, ByteStream, PutMeta};

/// Below this, a blob is written in one request; above it, as a multipart
/// upload. It is also the part size: S3's minimum for every part but the last.
const PART_BYTES: usize = 5 * 1024 * 1024;
/// Parts in flight at once during a multipart upload.
const PARTS_IN_FLIGHT: usize = 4;

pub struct ObjectStoreBlobStore {
    name: &'static str,
    store: Arc<dyn ObjectStore>,
}

impl ObjectStoreBlobStore {
    pub fn new(name: &'static str, store: Arc<dyn ObjectStore>) -> Self {
        Self { name, store }
    }
}

/// Builds the adapter for `ATOM_STORAGE_BACKEND=<backend>`.
pub async fn from_env(backend: &str) -> anyhow::Result<Arc<dyn BlobStore>> {
    let adapter = match backend {
        "local" => {
            let path = required("ATOM_STORAGE_LOCAL_PATH")?;
            tokio::fs::create_dir_all(&path)
                .await
                .map_err(|err| anyhow::anyhow!("ATOM_STORAGE_LOCAL_PATH {path}: {err}"))?;
            let store_path = path.clone();
            let store = tokio::task::spawn_blocking(move || {
                object_store::local::LocalFileSystem::new_with_prefix(&store_path)
            })
            .await
            .map_err(|err| anyhow::anyhow!("ATOM_STORAGE_LOCAL_PATH {path}: {err}"))?
            .map_err(|err| anyhow::anyhow!("ATOM_STORAGE_LOCAL_PATH {path}: {err}"))?;
            ObjectStoreBlobStore::new("local", Arc::new(store))
        }
        #[cfg(feature = "storage-s3")]
        "s3" => {
            let mut builder = object_store::aws::AmazonS3Builder::from_env()
                .with_bucket_name(required("ATOM_STORAGE_S3_BUCKET")?);
            if let Some(region) = optional("ATOM_STORAGE_S3_REGION") {
                builder = builder.with_region(region);
            }
            if let Some(endpoint) = optional("ATOM_STORAGE_S3_ENDPOINT") {
                builder = builder.with_endpoint(endpoint);
            }
            if let Some(key) = optional("ATOM_STORAGE_S3_ACCESS_KEY_ID") {
                builder = builder.with_access_key_id(key);
            }
            if let Some(secret) = optional("ATOM_STORAGE_S3_SECRET_ACCESS_KEY") {
                builder = builder.with_secret_access_key(secret);
            }
            // MinIO and SeaweedFS are commonly reached over plain HTTP inside
            // a private network, and address buckets by path.
            builder = builder
                .with_allow_http(flag("ATOM_STORAGE_S3_ALLOW_HTTP")?)
                .with_virtual_hosted_style_request(flag("ATOM_STORAGE_S3_VIRTUAL_HOSTED")?);
            ObjectStoreBlobStore::new("s3", Arc::new(builder.build()?))
        }
        #[cfg(feature = "storage-gcs")]
        "gcs" => {
            let mut builder = object_store::gcp::GoogleCloudStorageBuilder::from_env()
                .with_bucket_name(required("ATOM_STORAGE_GCS_BUCKET")?);
            if let Some(path) = optional("ATOM_STORAGE_GCS_SERVICE_ACCOUNT_PATH") {
                builder = builder.with_service_account_path(path);
            }
            ObjectStoreBlobStore::new("gcs", Arc::new(builder.build()?))
        }
        #[cfg(feature = "storage-azure")]
        "azure" => {
            let mut builder = object_store::azure::MicrosoftAzureBuilder::from_env()
                .with_account(required("ATOM_STORAGE_AZURE_ACCOUNT")?)
                .with_container_name(required("ATOM_STORAGE_AZURE_CONTAINER")?);
            if let Some(key) = optional("ATOM_STORAGE_AZURE_ACCESS_KEY") {
                builder = builder.with_access_key(key);
            }
            ObjectStoreBlobStore::new("azure", Arc::new(builder.build()?))
        }
        other => anyhow::bail!(
            "unknown ATOM_STORAGE_BACKEND {other:?}: expected memory, local{}{}{}",
            if cfg!(feature = "storage-s3") {
                ", s3"
            } else {
                ""
            },
            if cfg!(feature = "storage-gcs") {
                ", gcs"
            } else {
                ""
            },
            if cfg!(feature = "storage-azure") {
                ", azure"
            } else {
                ""
            },
        ),
    };
    Ok(Arc::new(adapter))
}

fn required(name: &str) -> anyhow::Result<String> {
    optional(name).ok_or_else(|| anyhow::anyhow!("{name} must be set for this storage backend"))
}

fn optional(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn flag(name: &str) -> anyhow::Result<bool> {
    match optional(name).as_deref() {
        None => Ok(false),
        Some("true" | "1" | "yes") => Ok(true),
        Some("false" | "0" | "no") => Ok(false),
        Some(other) => anyhow::bail!("{name} must be true or false, not {other:?}"),
    }
}

fn path(key: &BlobKey) -> Result<Path, BlobError> {
    Path::parse(key.as_str()).map_err(|_| BlobError::InvalidKey(key.to_string()))
}

fn backend(err: object_store::Error) -> BlobError {
    match err {
        object_store::Error::NotFound { path, .. } => BlobError::NotFound(path),
        other => BlobError::Backend(other.to_string()),
    }
}

fn meta(key: &BlobKey, object: &object_store::ObjectMeta) -> BlobMeta {
    BlobMeta {
        key: key.clone(),
        size: object.size,
        last_modified: Some(object.last_modified),
    }
}

struct MultipartAbortGuard {
    upload: Option<Box<dyn MultipartUpload>>,
}

impl MultipartAbortGuard {
    fn new(upload: Box<dyn MultipartUpload>) -> Self {
        Self {
            upload: Some(upload),
        }
    }

    fn as_mut(&mut self) -> &mut dyn MultipartUpload {
        self.upload
            .as_deref_mut()
            .expect("multipart upload already finalized")
    }

    fn disarm(&mut self) {
        self.upload = None;
    }

    async fn abort(&mut self) {
        if let Some(mut upload) = self.upload.take() {
            let _ = upload.abort().await;
        }
    }
}

impl Drop for MultipartAbortGuard {
    fn drop(&mut self) {
        if let Some(mut upload) = self.upload.take() {
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    let _ = upload.abort().await;
                });
            }
        }
    }
}

async fn put_multipart_with_upload(
    key: &BlobKey,
    upload: Box<dyn MultipartUpload>,
    mut buf: BytesMut,
    mut body: ByteStream,
) -> Result<BlobMeta, BlobError> {
    let mut guard = MultipartAbortGuard::new(upload);
    let mut in_flight = FuturesUnordered::new();
    let mut size = buf.len() as u64;

    while buf.len() >= PART_BYTES {
        while in_flight.len() >= PARTS_IN_FLIGHT {
            if let Some(Err(err)) = in_flight.next().await {
                drop(in_flight);
                guard.abort().await;
                return Err(backend(err));
            }
        }
        let part = buf.split_to(PART_BYTES).freeze();
        in_flight.push(guard.as_mut().put_part(PutPayload::from(part)));
    }

    while let Some(chunk) = body.next().await {
        let chunk: Bytes = match chunk {
            Ok(chunk) => chunk,
            Err(err) => {
                // Abort so no partial object is ever completed.
                drop(in_flight);
                guard.abort().await;
                return Err(err);
            }
        };
        size += chunk.len() as u64;
        buf.extend_from_slice(&chunk);
        while buf.len() >= PART_BYTES {
            while in_flight.len() >= PARTS_IN_FLIGHT {
                if let Some(Err(err)) = in_flight.next().await {
                    drop(in_flight);
                    guard.abort().await;
                    return Err(backend(err));
                }
            }
            let part = buf.split_to(PART_BYTES).freeze();
            in_flight.push(guard.as_mut().put_part(PutPayload::from(part)));
        }
    }

    if !buf.is_empty() {
        while in_flight.len() >= PARTS_IN_FLIGHT {
            if let Some(Err(err)) = in_flight.next().await {
                drop(in_flight);
                guard.abort().await;
                return Err(backend(err));
            }
        }
        let part = buf.freeze();
        in_flight.push(guard.as_mut().put_part(PutPayload::from(part)));
    }

    while let Some(res) = in_flight.next().await {
        if let Err(err) = res {
            drop(in_flight);
            guard.abort().await;
            return Err(backend(err));
        }
    }

    match guard.as_mut().complete().await {
        Ok(_) => {
            guard.disarm();
            Ok(BlobMeta {
                key: key.clone(),
                size,
                last_modified: None,
            })
        }
        Err(err) => {
            guard.abort().await;
            Err(backend(err))
        }
    }
}

#[async_trait]
impl BlobStore for ObjectStoreBlobStore {
    fn name(&self) -> &'static str {
        self.name
    }

    async fn put(
        &self,
        key: &BlobKey,
        mut body: ByteStream,
        _meta: PutMeta,
    ) -> Result<BlobMeta, BlobError> {
        let location = path(key)?;

        // Buffer up to one part. A body that ends within it -- a photo, most
        // documents -- is written in a single request.
        let mut head = BytesMut::new();
        let mut rest = None;
        while let Some(chunk) = body.next().await {
            let chunk = chunk?;
            head.extend_from_slice(&chunk);
            if head.len() >= PART_BYTES {
                rest = Some(());
                break;
            }
        }

        if rest.is_none() {
            let size = head.len() as u64;
            self.store
                .put(&location, PutPayload::from(head.freeze()))
                .await
                .map_err(backend)?;
            return Ok(BlobMeta {
                key: key.clone(),
                size,
                last_modified: None,
            });
        }

        let upload = self.store.put_multipart(&location).await.map_err(backend)?;
        put_multipart_with_upload(key, upload, head, body).await
    }

    async fn get(
        &self,
        key: &BlobKey,
        range: Option<Range<u64>>,
    ) -> Result<(BlobMeta, ByteStream), BlobError> {
        let options = GetOptions {
            range: range.map(GetRange::Bounded),
            ..GetOptions::default()
        };
        let result = self
            .store
            .get_opts(&path(key)?, options)
            .await
            .map_err(backend)?;
        let meta = meta(key, &result.meta);
        let stream = result.into_stream().map_err(backend).boxed();
        Ok((meta, stream))
    }

    async fn head(&self, key: &BlobKey) -> Result<BlobMeta, BlobError> {
        let object = self.store.head(&path(key)?).await.map_err(backend)?;
        Ok(meta(key, &object))
    }

    async fn delete(&self, key: &BlobKey) -> Result<(), BlobError> {
        match self.store.delete(&path(key)?).await {
            Ok(()) | Err(object_store::Error::NotFound { .. }) => Ok(()),
            Err(err) => Err(backend(err)),
        }
    }

    async fn delete_prefix(&self, prefix: &BlobKey) -> Result<u64, BlobError> {
        // `list` is segment-based: `a/tenant` never lists `a/tenant-b/...`.
        let listed: Vec<Path> = self
            .store
            .list(Some(&path(prefix)?))
            .map_ok(|object| object.location)
            .try_collect()
            .await
            .map_err(backend)?;
        let count = listed.len() as u64;
        let locations = futures_util::stream::iter(listed.into_iter().map(Ok)).boxed();
        self.store
            .delete_stream(locations)
            .try_for_each(|_| async { Ok(()) })
            .await
            .or_else(|err| match err {
                object_store::Error::NotFound { .. } => Ok(()),
                other => Err(backend(other)),
            })?;
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::sync::Notify;

    #[derive(Debug)]
    struct MockMultipartUpload {
        fail_complete: bool,
        aborted: Arc<AtomicUsize>,
        abort_notify: Arc<Notify>,
    }

    #[async_trait]
    impl MultipartUpload for MockMultipartUpload {
        fn put_part(&mut self, _data: PutPayload) -> object_store::UploadPart {
            Box::pin(std::future::ready(Ok(())))
        }

        async fn complete(&mut self) -> object_store::Result<object_store::PutResult> {
            if self.fail_complete {
                return Err(object_store::Error::Generic {
                    store: "mock",
                    source: "mock complete failure".into(),
                });
            }
            unreachable!("mock complete should only be reached when fail_complete is true")
        }

        async fn abort(&mut self) -> object_store::Result<()> {
            self.aborted.fetch_add(1, Ordering::SeqCst);
            self.abort_notify.notify_one();
            Ok(())
        }
    }

    #[tokio::test]
    async fn multipart_upload_aborts_when_complete_fails() {
        let key = BlobKey::parse("files/multipart-complete-fail").unwrap();
        let aborted = Arc::new(AtomicUsize::new(0));
        let abort_notify = Arc::new(Notify::new());
        let upload = Box::new(MockMultipartUpload {
            fail_complete: true,
            aborted: Arc::clone(&aborted),
            abort_notify,
        });
        let head = BytesMut::from(&vec![1u8; PART_BYTES][..]);
        let body: ByteStream = Box::pin(futures_util::stream::once(std::future::ready(Ok(
            Bytes::from_static(b"tail"),
        ))));

        let err = put_multipart_with_upload(&key, upload, head, body)
            .await
            .expect_err("complete failure should fail put");
        assert!(matches!(err, BlobError::Backend(_)), "unexpected {err:?}");
        assert_eq!(aborted.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn multipart_upload_aborts_when_body_stream_errors() {
        let key = BlobKey::parse("files/multipart-body-error").unwrap();
        let aborted = Arc::new(AtomicUsize::new(0));
        let abort_notify = Arc::new(Notify::new());
        let upload = Box::new(MockMultipartUpload {
            fail_complete: false,
            aborted: Arc::clone(&aborted),
            abort_notify,
        });
        let head = BytesMut::from(&vec![2u8; PART_BYTES][..]);
        let body: ByteStream = Box::pin(futures_util::stream::once(std::future::ready(Err(
            BlobError::Body("stream interrupted".into()),
        ))));

        let err = put_multipart_with_upload(&key, upload, head, body)
            .await
            .expect_err("body error should fail put");
        assert!(matches!(err, BlobError::Body(_)), "unexpected {err:?}");
        assert_eq!(aborted.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn multipart_upload_aborts_when_future_is_dropped() {
        let key = BlobKey::parse("files/multipart-drop").unwrap();
        let aborted = Arc::new(AtomicUsize::new(0));
        let abort_notify = Arc::new(Notify::new());
        let upload = Box::new(MockMultipartUpload {
            fail_complete: false,
            aborted: Arc::clone(&aborted),
            abort_notify: Arc::clone(&abort_notify),
        });
        let head = BytesMut::from(&vec![3u8; PART_BYTES][..]);
        let (started_tx, started_rx) = tokio::sync::oneshot::channel::<()>();
        let body: ByteStream = Box::pin(futures_util::stream::once(async move {
            let _ = started_tx.send(());
            std::future::pending::<Result<Bytes, BlobError>>().await
        }));

        {
            let fut = put_multipart_with_upload(&key, upload, head, body);
            tokio::pin!(fut);
            tokio::select! {
                res = &mut fut => panic!("upload should remain pending, got {res:?}"),
                res = started_rx => res.expect("stream should start"),
            }
        }

        tokio::time::timeout(std::time::Duration::from_secs(2), abort_notify.notified())
            .await
            .expect("dropping multipart upload future must spawn abort");
        assert_eq!(aborted.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn the_local_adapter_passes_the_conformance_suite() {
        let dir =
            std::env::temp_dir().join(format!("atom-storage-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = ObjectStoreBlobStore::new(
            "local",
            Arc::new(object_store::local::LocalFileSystem::new_with_prefix(&dir).unwrap()),
        );
        super::super::conformance::run(&store).await;
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn the_in_memory_object_store_passes_the_conformance_suite() {
        let store = ObjectStoreBlobStore::new(
            "object-store-memory",
            Arc::new(object_store::memory::InMemory::new()),
        );
        super::super::conformance::run(&store).await;
    }

    /// Runs against a real S3-compatible store (such as MinIO) when
    /// `ATOM_TEST_S3_BUCKET` and the usual `ATOM_STORAGE_S3_*` settings are
    /// set, and passes without one: the DB-gated CI jobs run ignored tests but
    /// provision no object store.
    #[cfg(feature = "storage-s3")]
    #[tokio::test]
    #[ignore]
    async fn the_s3_adapter_passes_the_conformance_suite() {
        let Ok(bucket) = std::env::var("ATOM_TEST_S3_BUCKET") else {
            eprintln!("ATOM_TEST_S3_BUCKET is not set; skipping the S3 conformance suite");
            return;
        };
        std::env::set_var("ATOM_STORAGE_S3_BUCKET", bucket);
        let store = from_env("s3").await.expect("configure s3");
        super::super::conformance::run(store.as_ref()).await;
    }
}
