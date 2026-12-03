//! Stockage média disque local (`LocalDiskFileStorage`) et processeur photo sécurisé (`ImagePhotoProcessor`).
//!
//! Sécurité (P6 amendement 6) :
//! - Taille maximale d'upload : 2 Mo (`MAX_PHOTO_UPLOAD_BYTES`).
//! - Détection du format réel par **magic bytes** (JPEG, PNG, WebP) — l'extension et le
//!   `Content-Type` client ne sont jamais crus sur parole.
//! - Limites strictes avant et pendant le décodage (`4096×4096` px, 16 MP max, 64 Mo RAM max)
//!   contre les bombes de décompression / images volontairement gigantesques en pixels.
//! - Redimensionnement automatique (`<= 1024×1024`) et ré-encodage propre (supprime les métadonnées EXIF).
//! - Validation stricte des clés serveur (`products/<uuid>.<ext>`), zéro path traversal possible.

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{ImageFormat, ImageReader, Limits};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use sunustock_application::{AppError, FileStorage, LoadedFile, PhotoProcessor, ProcessedPhoto};
use sunustock_domain::{BoxFuture, ProductId};
use tokio::fs;

/// Taille maximale brute acceptée pour une photo produit (2 Mio).
pub const MAX_PHOTO_UPLOAD_BYTES: usize = 2 * 1024 * 1024;

/// Largeur maximale autorisée au décodage (protection anti-bombe pixels).
pub const MAX_DECODE_WIDTH: u32 = 4_096;

/// Hauteur maximale autorisée au décodage (protection anti-bombe pixels).
pub const MAX_DECODE_HEIGHT: u32 = 4_096;

/// Nombre maximal total de pixels autorisé au décodage (`16 MP`).
pub const MAX_DECODE_PIXELS: u64 = 16_777_216;

/// Mémoire maximale allouée par le décodeur d'images (`64 Mio`).
pub const MAX_DECODE_ALLOC_BYTES: u64 = 64 * 1024 * 1024;

/// Dimension maximale conservée après redimensionnement (`1024×1024`).
pub const MAX_STORED_DIMENSION: u32 = 1_024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AllowedImageFormat {
    Jpeg,
    Png,
    WebP,
}

impl AllowedImageFormat {
    const fn image_format(self) -> ImageFormat {
        match self {
            Self::Jpeg => ImageFormat::Jpeg,
            Self::Png => ImageFormat::Png,
            Self::WebP => ImageFormat::WebP,
        }
    }

    const fn content_type(self) -> &'static str {
        match self {
            Self::Jpeg => "image/jpeg",
            Self::Png => "image/png",
            Self::WebP => "image/webp",
        }
    }

    const fn extension(self) -> &'static str {
        match self {
            Self::Jpeg => "jpg",
            Self::Png => "png",
            Self::WebP => "webp",
        }
    }
}

/// Détecte le format binaire réel à partir des signatures magiques (magic bytes).
fn detect_magic_format(bytes: &[u8]) -> Option<AllowedImageFormat> {
    if bytes.len() >= 3 && bytes[0..3] == [0xFF, 0xD8, 0xFF] {
        return Some(AllowedImageFormat::Jpeg);
    }
    if bytes.len() >= 8 && bytes[0..8] == [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A] {
        return Some(AllowedImageFormat::Png);
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(AllowedImageFormat::WebP);
    }
    None
}

fn strict_decode_limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_DECODE_WIDTH);
    limits.max_image_height = Some(MAX_DECODE_HEIGHT);
    limits.max_alloc = Some(MAX_DECODE_ALLOC_BYTES);
    limits
}

/// Processeur d'images produits (validation magic bytes, limites anti-bombe, redimensionnement & strip EXIF).
#[derive(Debug, Clone, Copy, Default)]
pub struct ImagePhotoProcessor;

impl PhotoProcessor for ImagePhotoProcessor {
    fn process(&self, raw_bytes: &[u8]) -> Result<ProcessedPhoto, AppError> {
        if raw_bytes.is_empty() {
            return Err(AppError::Validation {
                field: "photo",
                message: "le fichier image est vide".to_owned(),
            });
        }
        if raw_bytes.len() > MAX_PHOTO_UPLOAD_BYTES {
            return Err(AppError::PayloadTooLarge(format!(
                "la photo dépasse la taille maximale autorisée ({MAX_PHOTO_UPLOAD_BYTES} octets / 2 Mo)"
            )));
        }

        let detected = detect_magic_format(raw_bytes).ok_or_else(|| {
            AppError::UnsupportedMediaType(
                "format d'image non supporté ou signature binaire invalide (attendu : JPEG, PNG ou WebP)"
                    .to_owned(),
            )
        })?;

        // Étape 1 : lecture seule des dimensions d'en-tête AVANT toute allocation de pixels.
        let mut dim_reader =
            ImageReader::with_format(Cursor::new(raw_bytes), detected.image_format());
        dim_reader.limits(strict_decode_limits());
        let (orig_w, orig_h) =
            dim_reader
                .into_dimensions()
                .map_err(|err| AppError::Validation {
                    field: "photo",
                    message: format!("en-tête d'image invalide ou corrompu: {err}"),
                })?;

        let total_pixels = u64::from(orig_w).saturating_mul(u64::from(orig_h));
        if orig_w == 0
            || orig_h == 0
            || orig_w > MAX_DECODE_WIDTH
            || orig_h > MAX_DECODE_HEIGHT
            || total_pixels > MAX_DECODE_PIXELS
        {
            return Err(AppError::Validation {
                field: "photo",
                message: format!(
                    "dimensions d'image excessives ({orig_w}x{orig_h}) : maximum {MAX_DECODE_WIDTH}x{MAX_DECODE_HEIGHT} pixels ({MAX_DECODE_PIXELS} pixels au total)"
                ),
            });
        }

        // Étape 2 : décodage complet sous limites mémoire & dimensions strictes.
        let mut reader = ImageReader::with_format(Cursor::new(raw_bytes), detected.image_format());
        reader.limits(strict_decode_limits());
        let decoded = reader.decode().map_err(|err| AppError::Validation {
            field: "photo",
            message: format!(
                "impossible de décoder l'image (corrompue ou hors limites mémoire): {err}"
            ),
        })?;

        // Étape 3 : redimensionnement proportionnel si > 1024x1024.
        let resized =
            if decoded.width() > MAX_STORED_DIMENSION || decoded.height() > MAX_STORED_DIMENSION {
                decoded.resize(
                    MAX_STORED_DIMENSION,
                    MAX_STORED_DIMENSION,
                    FilterType::Triangle,
                )
            } else {
                decoded
            };

        let width = resized.width();
        let height = resized.height();

        // Étape 4 : ré-encodage propre (supprime métadonnées EXIF et charges utiles polyglottes).
        let mut out = Vec::new();
        match detected {
            AllowedImageFormat::Jpeg => {
                let rgb = resized.to_rgb8();
                let mut encoder = JpegEncoder::new_with_quality(&mut out, 85);
                encoder
                    .encode_image(&rgb)
                    .map_err(|err| AppError::Internal(format!("encodage JPEG échoué: {err}")))?;
            }
            AllowedImageFormat::Png => {
                resized
                    .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
                    .map_err(|err| AppError::Internal(format!("encodage PNG échoué: {err}")))?;
            }
            AllowedImageFormat::WebP => {
                resized
                    .write_to(&mut Cursor::new(&mut out), ImageFormat::WebP)
                    .map_err(|err| AppError::Internal(format!("encodage WebP échoué: {err}")))?;
            }
        }

        Ok(ProcessedPhoto {
            bytes: out,
            content_type: detected.content_type(),
            extension: detected.extension(),
            width,
            height,
        })
    }
}

/// Implémentation disque local de `FileStorage` pour le développement (remplaçable par S3 sans
/// modifier la couche applicative).
#[derive(Debug, Clone)]
pub struct LocalDiskFileStorage {
    root: PathBuf,
}

impl LocalDiskFileStorage {
    /// Crée le stockage disque sous `root` (ex. `./storage/media`).
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Retourne le répertoire racine configuré.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Résout une clé serveur validée en chemin physique garanti sous `self.root`.
    fn resolve_safe_path(&self, key: &str) -> Result<(PathBuf, &'static str), AppError> {
        let content_type = validate_storage_key(key)?;
        Ok((self.root.join(key), content_type))
    }
}

/// Valide qu'une clé média respecte strictement `products/<uuid>.(jpg|png|webp)` (zéro path traversal).
fn validate_storage_key(key: &str) -> Result<&'static str, AppError> {
    let Some(filename) = key.strip_prefix("products/") else {
        return Err(AppError::Validation {
            field: "photo_key",
            message: "clé de stockage média invalide".to_owned(),
        });
    };

    if filename.contains('/') || filename.contains('\\') || filename.contains("..") {
        return Err(AppError::Validation {
            field: "photo_key",
            message: "clé de stockage média interdite".to_owned(),
        });
    }

    let Some((stem, ext)) = filename.rsplit_once('.') else {
        return Err(AppError::Validation {
            field: "photo_key",
            message: "extension de clé média manquante".to_owned(),
        });
    };

    if stem.is_empty()
        || !stem
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(AppError::Validation {
            field: "photo_key",
            message: "identifiant de fichier média invalide".to_owned(),
        });
    }

    match ext {
        "jpg" => Ok("image/jpeg"),
        "png" => Ok("image/png"),
        "webp" => Ok("image/webp"),
        _ => Err(AppError::Validation {
            field: "photo_key",
            message: "extension média non autorisée".to_owned(),
        }),
    }
}

impl FileStorage for LocalDiskFileStorage {
    fn store(
        &self,
        key: &str,
        bytes: &[u8],
        _content_type: &str,
    ) -> BoxFuture<'_, Result<(), AppError>> {
        let key = key.to_owned();
        let payload = bytes.to_vec();
        Box::pin(async move {
            let (dest_path, _) = self.resolve_safe_path(&key)?;
            if let Some(parent) = dest_path.parent() {
                fs::create_dir_all(parent).await.map_err(|err| {
                    AppError::Internal(format!("création dossier média échouée: {err}"))
                })?;
            }

            // Écriture atomique via fichier temporaire dans le même répertoire.
            let tmp_name = format!(".tmp-{}.part", uuid::Uuid::now_v7());
            let tmp_path = dest_path
                .parent()
                .map_or_else(|| self.root.join(&tmp_name), |dir| dir.join(&tmp_name));

            fs::write(&tmp_path, &payload).await.map_err(|err| {
                AppError::Internal(format!("écriture temporaire média échouée: {err}"))
            })?;

            if let Err(err) = fs::rename(&tmp_path, &dest_path).await {
                let _ = fs::remove_file(&tmp_path).await;
                return Err(AppError::Internal(format!(
                    "déplacement atomique média échoué: {err}"
                )));
            }

            Ok(())
        })
    }

    fn read(&self, key: &str) -> BoxFuture<'_, Result<Option<LoadedFile>, AppError>> {
        let key = key.to_owned();
        Box::pin(async move {
            let (path, content_type) = self.resolve_safe_path(&key)?;
            match fs::read(&path).await {
                Ok(bytes) => Ok(Some(LoadedFile {
                    bytes,
                    content_type: content_type.to_owned(),
                })),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(err) => Err(AppError::Internal(format!(
                    "lecture fichier média échouée: {err}"
                ))),
            }
        })
    }

    fn delete(&self, key: &str) -> BoxFuture<'_, Result<(), AppError>> {
        let key = key.to_owned();
        Box::pin(async move {
            let (path, _) = self.resolve_safe_path(&key)?;
            match fs::remove_file(&path).await {
                Ok(()) => Ok(()),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(err) => Err(AppError::Internal(format!(
                    "suppression fichier média échouée: {err}"
                ))),
            }
        })
    }

    fn url(&self, product_id: ProductId) -> String {
        format!("/api/v1/products/{product_id}/photo")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, RgbImage};

    fn make_sample_image(width: u32, height: u32, fmt: ImageFormat) -> Result<Vec<u8>, String> {
        let img = DynamicImage::ImageRgb8(RgbImage::from_fn(width, height, |x, y| {
            let r = u8::try_from((x * 7) % 256).unwrap_or(0);
            let g = u8::try_from((y * 11) % 256).unwrap_or(0);
            image::Rgb([r, g, 128])
        }));
        let mut buf = Vec::new();
        img.write_to(&mut Cursor::new(&mut buf), fmt)
            .map_err(|e| e.to_string())?;
        Ok(buf)
    }

    /// Fabrique un PNG minimalement valide portant un en-tête IHDR de `width × height` pixels
    /// (ex. `10_000 × 10_000` = 100 MP) tout en ne pesant que quelques dizaines d'octets (< 2 Mo).
    fn craft_huge_dimension_png_bomb(width: u32, height: u32) -> Vec<u8> {
        fn crc32(data: &[u8]) -> u32 {
            let mut crc: u32 = 0xFFFF_FFFF;
            for &byte in data {
                crc ^= u32::from(byte);
                for _ in 0..8 {
                    let mask = (crc & 1).wrapping_neg();
                    crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
                }
            }
            !crc
        }

        fn push_chunk(out: &mut Vec<u8>, chunk_type: [u8; 4], payload: &[u8]) {
            let len = u32::try_from(payload.len()).unwrap_or(0);
            out.extend_from_slice(&len.to_be_bytes());
            out.extend_from_slice(&chunk_type);
            out.extend_from_slice(payload);
            let mut crc_input = Vec::with_capacity(4 + payload.len());
            crc_input.extend_from_slice(&chunk_type);
            crc_input.extend_from_slice(payload);
            out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
        }

        let mut png = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
        let mut ihdr = Vec::with_capacity(13);
        ihdr.extend_from_slice(&width.to_be_bytes());
        ihdr.extend_from_slice(&height.to_be_bytes());
        ihdr.push(8); // bit depth
        ihdr.push(2); // color type RGB
        ihdr.push(0); // compression
        ihdr.push(0); // filter
        ihdr.push(0); // interlace
        push_chunk(&mut png, *b"IHDR", &ihdr);
        push_chunk(&mut png, *b"IEND", &[]);
        png
    }

    #[test]
    fn processes_jpeg_png_webp_and_resizes_oversized_valid_images()
    -> Result<(), Box<dyn std::error::Error>> {
        let proc = ImagePhotoProcessor;

        // JPEG 1600x800 -> redimensionné en 1024x512
        let jpeg = make_sample_image(1600, 800, ImageFormat::Jpeg)?;
        let out_jpg = proc.process(&jpeg)?;
        assert_eq!(out_jpg.content_type, "image/jpeg");
        assert_eq!(out_jpg.extension, "jpg");
        assert!(out_jpg.width <= MAX_STORED_DIMENSION);
        assert!(out_jpg.height <= MAX_STORED_DIMENSION);
        assert!(out_jpg.bytes.starts_with(&[0xFF, 0xD8, 0xFF]));

        // PNG 64x64 -> conservé tel quel
        let png = make_sample_image(64, 64, ImageFormat::Png)?;
        let out_png = proc.process(&png)?;
        assert_eq!(out_png.content_type, "image/png");
        assert_eq!(out_png.width, 64);
        assert_eq!(out_png.height, 64);

        // WebP 80x40 -> accepté et ré-encodé en WebP
        let webp = make_sample_image(80, 40, ImageFormat::WebP)?;
        let out_webp = proc.process(&webp)?;
        assert_eq!(out_webp.content_type, "image/webp");
        assert_eq!(out_webp.extension, "webp");
        assert_eq!(&out_webp.bytes[0..4], b"RIFF");
        assert_eq!(&out_webp.bytes[8..12], b"WEBP");
        Ok(())
    }

    #[test]
    fn rejects_oversized_payload_fake_executable_and_pixel_decompression_bomb() {
        let proc = ImagePhotoProcessor;

        // 1. Trop volumineux (> 2 Mio) -> 413 Payload Too Large
        let oversized = vec![0xFFu8; MAX_PHOTO_UPLOAD_BYTES + 1];
        assert!(matches!(
            proc.process(&oversized),
            Err(AppError::PayloadTooLarge(_))
        ));

        // 2. Faux JPEG contenant un exécutable ELF -> 415 Unsupported Media Type
        let fake_elf = b"\x7fELF\x02\x01\x01\x00fake-binary-renamed-to-photo.jpg";
        assert!(matches!(
            proc.process(fake_elf),
            Err(AppError::UnsupportedMediaType(_))
        ));

        // 3. Bombe de décompression : PNG < 100 octets déclarant 10_000 × 10_000 pixels (100 MP) -> 422 sans OOM
        let pixel_bomb = craft_huge_dimension_png_bomb(10_000, 10_000);
        assert!(pixel_bomb.len() < 128);
        let res = proc.process(&pixel_bomb);
        assert!(
            matches!(res, Err(AppError::Validation { field: "photo", .. })),
            "une bombe pixels 10000x10000 doit être refusée avec 422, reçu: {res:?}"
        );
    }

    #[tokio::test]
    async fn local_disk_storage_stores_reads_deletes_and_blocks_traversal()
    -> Result<(), Box<dyn std::error::Error>> {
        let tmp_dir =
            std::env::temp_dir().join(format!("sunustock-media-test-{}", uuid::Uuid::now_v7()));
        let storage = LocalDiskFileStorage::new(&tmp_dir);

        // Traversal bloqué
        assert!(matches!(
            storage.store("../escape.jpg", b"abc", "image/jpeg").await,
            Err(AppError::Validation { .. })
        ));
        assert!(matches!(
            storage
                .store("products/../../etc/passwd", b"abc", "image/jpeg")
                .await,
            Err(AppError::Validation { .. })
        ));

        let key = format!("products/{}.jpg", uuid::Uuid::now_v7());
        storage.store(&key, b"payload-1", "image/jpeg").await?;
        let loaded = storage.read(&key).await?;
        assert_eq!(
            loaded.as_ref().map(|f| f.bytes.as_slice()),
            Some(b"payload-1".as_slice())
        );
        assert_eq!(
            loaded.as_ref().map(|f| f.content_type.as_str()),
            Some("image/jpeg")
        );

        storage.delete(&key).await?;
        assert!(storage.read(&key).await?.is_none());

        let _ = fs::remove_dir_all(&tmp_dir).await;
        Ok(())
    }
}
