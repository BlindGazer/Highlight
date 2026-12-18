//! Bounded, asynchronous preview of the visible draft rows.
use super::{Settings, preview_pixels};
use gpui::{AnyView, App, AppContext, Bounds, Context, ImageSource, Pixels, RenderImage, ScrollHandle, Styled, WeakEntity, Window};
use std::{collections::BTreeMap, io::{Read, Write}, ops::Range, path::{Path, PathBuf}, sync::Arc};

type Images = BTreeMap<PathBuf, Arc<RenderImage>>;
pub(crate) type LoadGalleryPage = fn(&Path, &[PathBuf], [u32; 2], usize) -> Images;

// There is one Settings window. During close/reopen its last background
// task can outlive the view, including the interval before result delivery.
// Transfer the budget only when both the view and that result have gone.
struct BitmapLease;
static IN_USE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

impl BitmapLease {
    fn acquire() -> Option<Arc<Self>> {
        use std::sync::atomic::Ordering::{Acquire, Relaxed};
        IN_USE.compare_exchange(false, true, Acquire, Relaxed).ok().map(|_| Arc::new(Self))
    }
}

impl Drop for BitmapLease {
    fn drop(&mut self) { IN_USE.store(false, std::sync::atomic::Ordering::Release); }
}

#[cfg(test)]
thread_local! { pub(super) static EXPANSIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }

// A very large visible page can exceed the decoded bitmap budget. Keep the
// excess tiles losslessly compressed, not downscaled. No original is reopened
// during paint, and only one temporary BGRA buffer is needed on the UI thread.
struct PackedTile {
    key: Arc<RenderImage>,
    width: u32,
    height: u32,
    bytes: Vec<u8>,
}

impl PackedTile {
    fn pack(image: &RenderImage) -> Option<Self> {
        let size = image.size(0);
        let mut encoder = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder.write_all(image.as_bytes(0)?).ok()?;
        // GPUI keys the atlas by image ID and frame index. Keep one frame
        // with no pixels solely for drop_image, never as a displayed image.
        let mut key = RenderImage::new([image::Frame::new(image::RgbaImage::new(0, 0))]);
        key.id = image.id;
        Some(Self { key: Arc::new(key), width: size.width.0 as u32, height: size.height.0 as u32,
            bytes: encoder.finish().ok()? })
    }

    fn expand(&self) -> Option<Arc<RenderImage>> {
        #[cfg(test)]
        EXPANSIONS.set(EXPANSIONS.get() + 1);
        let mut bgra = image::RgbaImage::new(self.width, self.height);
        flate2::read::DeflateDecoder::new(self.bytes.as_slice()).read_exact(&mut bgra).ok()?;
        let mut image = RenderImage::new([image::Frame::new(bgra)]);
        image.id = self.key.id;
        Some(Arc::new(image))
    }
}

type Packed = BTreeMap<PathBuf, Arc<PackedTile>>;

// Cache the paint primitives, not another full-resolution bitmap. GPUI
// invalidates them when bounds, clipping or the window itself changes.
struct PackedView(Arc<PackedTile>);

impl gpui::Render for PackedView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl gpui::IntoElement {
        let tile = self.0.clone();
        gpui::canvas(|_, _, _| (), move |bounds, (), w, _| {
            if let Some(image) = tile.expand() {
                let fitted = gpui::ObjectFit::Contain.get_bounds(bounds, image.size(0));
                if let Err(error) = w.paint_image(fitted, Default::default(), image, 0, false) {
                    eprintln!("Gallery image: {error}");
                }
            }
        }).size_full()
    }
}

#[cfg(test)]
pub(crate) fn check_visible_page(
    folder: &Path, paths: &[PathBuf], pixels: [u32; 2], budget: usize, load: LoadGalleryPage,
    inspect: impl Fn(usize, &[u8]),
) {
    let limit = resident_limit(pixels, paths.len(), budget);
    let (images, packed) = load_visible(paths, pixels, limit, budget,
        |batch, available| load(folder, batch, pixels, available));
    assert_eq!(images.len(), paths.len());
    let resident = images.values().map(|img| img.as_bytes(0).unwrap().len()).sum::<usize>();
    assert!(resident <= limit);
    if !packed.is_empty() {
        let slots = if concurrent_paint(pixels, budget) { 2 } else { 1 };
        assert!(resident + slots * tile_bytes(pixels) <= budget);
    }
    for (index, path) in paths.iter().enumerate() {
        let image = match packed.get(path) {
            Some(tile) => tile.expand().unwrap(),
            None => images[path].clone(),
        };
        assert_eq!(image.id, images[path].id);
        inspect(index, image.as_bytes(0).unwrap());
    }
}

fn tile_bytes([width, height]: [u32; 2]) -> usize {
    (width as usize).saturating_mul(height as usize).saturating_mul(4).saturating_add(54)
}

fn concurrent_paint(pixels: [u32; 2], budget: usize) -> bool {
    tile_bytes(pixels) <= budget / 2
}

// Reserve space for one paint and one concurrent background decode. Ordinary
// pages still use the original single batch and share already visible sprites.
fn resident_limit(pixels: [u32; 2], count: usize, budget: usize) -> usize {
    let tile = tile_bytes(pixels);
    if tile.saturating_mul(count) <= budget { budget } else { budget.saturating_sub(tile.saturating_mul(2)) }
}

fn load_visible(
    paths: &[PathBuf], pixels: [u32; 2], remaining: usize, budget: usize,
    mut load: impl FnMut(&[PathBuf], usize) -> Images,
) -> (Images, Packed) {
    let tile = tile_bytes(pixels);
    let split = (remaining / tile).min(paths.len());
    let mut images = if split == 0 { Images::new() } else { load(&paths[..split], remaining) };
    let mut packed = Packed::new();
    for path in &paths[split..] {
        let Some(image) = load(std::slice::from_ref(path), tile.min(budget)).remove(path) else { continue };
        if let Some(data) = PackedTile::pack(&image) {
            images.insert(path.clone(), data.key.clone());
            packed.insert(path.clone(), Arc::new(data));
        }
    }
    (images, packed)
}

#[derive(Clone, PartialEq, Eq)]
struct Page {
    tiles: Range<usize>,
    pixels: [u32; 2],
}

pub(super) struct GalleryPreview {
    load: LoadGalleryPage,
    desired: Option<Page>,
    displayed: Option<Page>,
    incomplete_attempts: u8,
    images: Images,
    packed: BTreeMap<PathBuf, AnyView>,
    image_pixels: Option<[u32; 2]>,
    retired: Vec<Arc<RenderImage>>,
    retire_epoch: u64,
    budget: usize,
    pending: bool,
    generation: u64,
    lease: Option<Arc<BitmapLease>>,
}

impl GalleryPreview {
    pub(super) fn new(load: LoadGalleryPage, budget: usize) -> Self {
        Self { load, budget, desired: None, displayed: None, incomplete_attempts: 0, images: Images::new(), packed: BTreeMap::new(),
            image_pixels: None, retired: Vec::new(), retire_epoch: 0, pending: false, generation: 0, lease: None }
    }

    fn retain_images(&mut self, paths: &[PathBuf], pixels: Option<[u32; 2]>) {
        let before = self.retired.len();
        let same_scale = self.image_pixels == pixels;
        // Existing sources may be much smaller than the target. A subset of
        // the current page requires no new decode and fits by construction.
        let needs_load = !same_scale || paths.iter().any(|path| !self.images.contains_key(path));
        let mut remaining = if needs_load {
            pixels.map_or(0, |size| resident_limit(size, paths.len(), self.budget))
        } else { self.budget };
        let ordinary = needs_load && remaining == self.budget;
        self.images.retain(|path, image| {
            let packed = self.packed.contains_key(path);
            let bytes = if packed { 0 } else { image.as_bytes(0).map_or(0, |b| b.len() + 54) };
            let keep = same_scale && paths.contains(path) && bytes <= remaining && !(ordinary && packed);
            if keep {
                remaining -= bytes;
            } else {
                self.packed.remove(path);
                self.retired.push(image.clone());
            }
            keep
        });
        if self.retired.len() != before {
            self.retire_epoch = self.retire_epoch.wrapping_add(1);
            self.displayed = None;
        }
        self.image_pixels = pixels;
    }

    pub(super) fn retire_epoch(&self) -> u64 { self.retire_epoch }

    fn confirm_frame(&mut self, rendered_epoch: u64) -> Vec<Arc<RenderImage>> {
        if self.retire_epoch == rendered_epoch { std::mem::take(&mut self.retired) } else { Vec::new() }
    }

    pub(super) fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.desired = None;
        self.displayed = None;
        self.incomplete_attempts = 0;
        self.retain_images(&[], None);
    }

    fn accept_loaded(&mut self, page: Page, requested: &[PathBuf], images: Images) {
        self.images.extend(images);
        if requested.iter().all(|path| self.images.contains_key(path)) {
            self.displayed = Some(page);
            self.incomplete_attempts = 0;
        } else {
            self.displayed = None;
            self.incomplete_attempts += 1;
        }
    }

    pub(super) fn get(&self, path: &Path, pixels: [u32; 2]) -> Option<ImageSource> {
        if self.image_pixels != Some(pixels) || self.packed.contains_key(path) { return None; }
        self.images.get(path).cloned().map(ImageSource::Render)
    }

    fn can_paint_packed(&self, pixels: [u32; 2]) -> bool {
        // set_page starts work only after paint; its completion notifies us.
        // With room for only one tile, never expand while that slot is in use.
        self.image_pixels == Some(pixels) && (!self.pending || concurrent_paint(pixels, self.budget))
    }

    pub(super) fn packed(&self, path: &Path, pixels: [u32; 2]) -> Option<AnyView> {
        if !self.can_paint_packed(pixels) { return None; }
        self.packed.get(path).cloned()
    }
}

fn visible_tiles(rows: Range<usize>, first: usize, columns: usize, count: usize) -> Range<usize> {
    let tile = |index: usize| index.saturating_sub(first).saturating_mul(columns).min(count);
    tile(rows.start)..tile(rows.end)
}

pub(super) fn watch_visible_rows(
    view: WeakEntity<Settings>, scroll: ScrollHandle, first: usize, columns: usize, count: usize, rendered_epoch: u64,
) -> impl Fn(Vec<Bounds<Pixels>>, &mut Window, &mut App) {
    move |_, window, cx| {
        // GPUI publishes child bounds and applies the scroll offset before this
        // prepaint callback. Preserve the existing rows and their tab stops.
        let mut rows = scroll.top_item()..scroll.bottom_item().saturating_add(1);
        // bottom_item() may return the next child when the edge is in a gap.
        let bounds = scroll.bounds();
        let offset = scroll.offset().y;
        let intersects = |i| scroll.bounds_for_item(i).is_some_and(|row| {
            row.top() + offset < bounds.bottom() && row.bottom() + offset > bounds.top()
        });
        while rows.start < rows.end && !intersects(rows.start) { rows.start += 1; }
        while rows.start < rows.end && !intersects(rows.end - 1) { rows.end -= 1; }
        let tiles = visible_tiles(rows, first, columns, count);
        let page = (!tiles.is_empty()).then(|| Page {
            tiles, pixels: preview_pixels(window.viewport_size().width.into(), window.scale_factor()),
        });
        let view = view.clone();
        // The deferred callback runs after the draw using these images. Its
        // epoch, captured by Render, proves later evictions were not drawn.
        window.defer(cx, move |window, cx| {
            let _ = view.update(cx, |settings, cx| set_page(settings, page, rendered_epoch, window, cx));
        });
    }
}

fn set_page(settings: &mut Settings, page: Option<Page>, rendered_epoch: u64, window: &mut Window, cx: &mut Context<Settings>) {
    let Some(preview) = &mut settings.gallery else { return; };
    for image in preview.confirm_frame(rendered_epoch) {
        let _ = window.drop_image(image);
    }
    if preview.desired != page {
        preview.incomplete_attempts = 0;
        preview.desired = page;
    }
    // Retry only missing tiles once. A permanently unavailable file must not
    // trigger an endless draw/load loop. A new page or catalog resets the limit.
    if preview.incomplete_attempts >= 2 { return; }
    if preview.pending || (preview.displayed == preview.desired && (preview.desired.is_some() || preview.images.is_empty())) { return; }
    let paths = preview.desired.as_ref().and_then(|page| settings.folder.tiles().get(page.tiles.clone()))
        .unwrap_or_default().iter().map(|tile| tile.path.clone()).collect::<Vec<_>>();
    preview.retain_images(&paths, preview.desired.as_ref().map(|page| page.pixels));
    if !preview.retired.is_empty() {
        // Do not free, or replace with newly allocated images, until a frame
        // that no longer references the retired sprites has been presented.
        cx.notify();
        return;
    }
    let (Some(page), Some(folder)) = (preview.desired.clone(), settings.folder.path()) else {
        preview.displayed = None;
        return;
    };
    let paths = paths.into_iter().filter(|path| !preview.images.contains_key(path)).collect::<Vec<_>>();
    if paths.is_empty() {
        preview.displayed = Some(page);
        return;
    }
    let budget = preview.budget;
    let limit = resident_limit(page.pixels, page.tiles.len(), budget);
    let remaining = preview.images.iter().fold(limit, |budget, (path, image)| {
        if preview.packed.contains_key(path) { budget } else {
            budget.saturating_sub(image.as_bytes(0).map_or(0, |bytes| bytes.len().saturating_add(54)))
        }
    });
    let folder = folder.to_path_buf();
    if preview.lease.is_none() { preview.lease = BitmapLease::acquire(); }
    let Some(lease) = preview.lease.clone() else {
        let id = cx.entity_id();
        window.on_next_frame(move |_, cx| cx.notify(id));
        return;
    };
    let load = preview.load;
    let generation = preview.generation;
    let pixels = page.pixels;
    preview.pending = true;
    let job = cx.background_executor().spawn(async move {
        let (images, packed) = load_visible(&paths, pixels, remaining, budget,
            |batch, available| load(&folder, batch, pixels, available));
        (paths, images, packed, lease)
    });
    cx.spawn_in(window, async move |view, cx| {
        let (requested, images, packed, _lease) = job.await;
        let _ = view.update_in(cx, |settings, _, cx| {
            let Some(preview) = &mut settings.gallery else { return; };
            preview.pending = false;
            if preview.generation == generation && preview.desired.as_ref() == Some(&page) {
                preview.packed.extend(packed.into_iter().map(|(path, data)| {
                    let view = AnyView::from(cx.new(|_| PackedView(data)));
                    (path, view.cached(gpui::StyleRefinement::default().size_full()))
                }));
                preview.accept_loaded(page, &requested, images);
            }
            // Stale output is dropped, then the current visible rows can queue
            // their request. At most one page is being decoded per window.
            cx.notify();
        });
    }).detach();
}

#[cfg(test)]
#[test]
fn shared_paint_and_reopened_window_cannot_spend_the_same_slot() {
    use std::sync::mpsc::channel;
    let pixels = [128, 72];
    let tile = tile_bytes(pixels);
    let make = || Arc::new(RenderImage::new([image::Frame::new(image::RgbaImage::new(128, 72))]));
    let shared = PackedTile::pack(&make()).unwrap();
    for slots in [1, 2, 4] {
        let budget = tile * slots + tile / 2;
        let limit = resident_limit(pixels, 7, budget);
        let mut old = GalleryPreview::new(|_, _, _, _| Images::new(), budget);
        old.image_pixels = Some(pixels);
        old.lease = Some(BitmapLease::acquire().unwrap());
        let lease = old.lease.clone().unwrap();
        old.pending = true;
        let (ready, observe) = channel();
        let (release, resume) = channel();
        let worker = std::thread::spawn(move || {
            let paths = (0..6).map(|i| PathBuf::from(format!("{i}.png"))).collect::<Vec<_>>();
            let mut live = Vec::new();
            let mut peak = 0;
            let mut paused = false;
            let (images, packed) = load_visible(&paths, pixels, limit, budget, |batch, available| {
                let result = batch.iter().map(|p| (p.clone(), make())).collect::<Images>();
                assert!(result.len() * tile <= available);
                live.extend(result.values().map(Arc::downgrade));
                let bytes = live.iter().filter_map(|weak| weak.upgrade())
                    .map(|img| img.as_bytes(0).unwrap().len() + 54).sum::<usize>();
                peak = peak.max(bytes);
                if batch.len() == 1 && !paused {
                    ready.send(bytes).unwrap();
                    resume.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
                    paused = true;
                }
                result
            });
            (images, packed, peak, lease)
        });
        let in_flight = observe.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        let paint = old.can_paint_packed(pixels).then(|| shared.expand().unwrap());
        let painting = paint.as_ref().map_or(0, |image| image.as_bytes(0).unwrap().len() + 54);
        assert_eq!(painting > 0, slots >= 2);
        assert!(painting + in_flight <= budget);
        drop(paint);
        drop(old);
        assert!(BitmapLease::acquire().is_none(), "old decode still running");
        release.send(()).unwrap();
        let result = worker.join().unwrap();
        assert_eq!(result.0.len(), 6);
        assert_eq!(result.2, in_flight);
        assert!(BitmapLease::acquire().is_none(), "old result not yet retired");
        drop(result);
        let _new = BitmapLease::acquire().unwrap();
        assert_eq!(shared.expand().unwrap().as_bytes(0).unwrap().len(), tile - 54);
        eprintln!("live {} + paint {painting} <= {budget}", in_flight);
    }
}

#[cfg(test)]
#[test]
fn eight_of_nine_is_not_a_completed_page() {
    let catalog = (0..12).map(|n| PathBuf::from(format!("{n}.{}", if n % 2 == 0 { "png" } else { "bmp" })))
        .collect::<Vec<_>>();
    let mut preview = GalleryPreview::new(|_, _, _, _| Images::new(), 1 << 20);
    for (tiles, pixels) in [(0..9, [80, 45]), (3..12, [160, 90]), (0..9, [80, 45])] {
        let paths = &catalog[tiles.clone()];
        let page = Page { tiles, pixels };
        let old_epoch = preview.retire_epoch();
        let old_count = preview.images.len();
        preview.retain_images(paths, Some(pixels));
        assert!(preview.images.is_empty()); // even overlapping paths need a new size
        assert!(preview.confirm_frame(old_epoch).is_empty());
        assert_eq!(preview.confirm_frame(preview.retire_epoch()).len(), old_count);
        let tile = || Arc::new(RenderImage::new([image::Frame::new(image::RgbaImage::new(pixels[0], pixels[1]))]));
        let partial = paths[..8].iter().map(|p| (p.clone(), tile())).collect();
        preview.accept_loaded(page.clone(), paths, partial);
        assert!(preview.displayed.is_none());
        assert_eq!(preview.incomplete_attempts, 1);
        preview.accept_loaded(page.clone(), &paths[8..], Images::from([(paths[8].clone(), tile())]));
        assert!(preview.displayed == Some(page));
        assert_eq!(preview.images.len(), 9);
        assert!(paths.iter().all(|p| preview.get(p, pixels).is_some()));
        assert_eq!(preview.incomplete_attempts, 0);
    }
}

#[cfg(test)]
#[test]
fn visible_preview_indices_are_separate_from_catalog() {
    assert_eq!(visible_tiles(0..3, 3, 3, 43), 0..0);
    assert_eq!(visible_tiles(1..5, 3, 3, 43), 0..6);
    assert_eq!(visible_tiles(15..19, 3, 3, 43), 36..43);
    assert_eq!(visible_tiles(40..48, 4, 1, 43), 36..43);
    assert_eq!(visible_tiles(19..20, 3, 3, 43), 43..43);
}

#[cfg(test)]
#[test]
fn gallery_atlas_retires_only_after_frame_ack_and_keeps_shared_tiles() {
    let make = || {
        let pixel = image::RgbaImage::from_pixel(1, 1, image::Rgba([255; 4]));
        Arc::new(RenderImage::new([image::Frame::new(pixel)]))
    };
    let old = make();
    let shared = make();
    let pixels = [320, 180];
    let old_path = PathBuf::from("old.bmp");
    let shared_path = PathBuf::from("shared.bmp");
    let mut preview = GalleryPreview::new(|_, _, _, _| Images::new(), 1024);
    preview.image_pixels = Some(pixels);
    preview.images.insert(old_path.clone(), old.clone());
    preview.images.insert(shared_path.clone(), shared.clone());
    let old_epoch = preview.retire_epoch();

    preview.retain_images(std::slice::from_ref(&shared_path), Some(pixels));
    assert!(preview.get(&old_path, pixels).is_none());
    assert!(matches!(preview.get(&shared_path, pixels), Some(ImageSource::Render(img)) if Arc::ptr_eq(&img, &shared)));
    assert!(preview.confirm_frame(old_epoch).is_empty());
    let changed_epoch = preview.retire_epoch();
    let retired = preview.confirm_frame(changed_epoch);
    assert_eq!(retired.len(), 1);
    assert!(Arc::ptr_eq(&retired[0], &old));

    preview.invalidate();
    assert!(preview.confirm_frame(changed_epoch).is_empty());
    let empty_epoch = preview.retire_epoch();
    let retired = preview.confirm_frame(empty_epoch);
    assert_eq!(retired.len(), 1);
    assert!(Arc::ptr_eq(&retired[0], &shared));
}
