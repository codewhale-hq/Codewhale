import { desktopMedia, mediaForShot, type DesktopMedia, type DesktopShotId } from "@/lib/desktop-media";

export type { DesktopShotId };

const NARROW_MEDIA = "(max-width: 40rem)";
const CAPTURE_SCALE = 2;

const baseOf = (media: DesktopMedia) => `/${media.outDir.replace(/^public\//, "")}`;
const largestOf = (media: DesktopMedia) => Math.max(...media.widths);

export function desktopShotPointWidth(id: DesktopShotId, media: DesktopMedia = desktopMedia()): number | null {
  const shot = mediaForShot(id, media).shots.find((entry) => entry.id === id);
  return shot?.crop ? shot.crop.width / CAPTURE_SCALE : null;
}

function sourceSet(media: DesktopMedia, id: DesktopShotId, theme: string, format: string) {
  const seen = new Set<number>();
  return [...media.widths]
    .sort((a, b) => a - b)
    .map((w) => `${id}-${theme}-${w}.${format}`)
    .map((file) => ({ file, width: media.outputs[file].width }))
    .filter(({ width }) => (seen.has(width) ? false : (seen.add(width), true)))
    .map(({ file, width }) => `${baseOf(media)}/${file} ${width}w`)
    .join(", ");
}

export function DesktopShot({
  id,
  narrow,
  alt,
  sizes = "(max-width: 900px) 100vw, 1100px",
  eager = false,
  media = desktopMedia(),
}: {
  id: DesktopShotId;
  narrow?: DesktopShotId;
  alt: string;
  sizes?: string;
  eager?: boolean;
  media?: DesktopMedia;
}) {
  const wide = mediaForShot(id, media);
  const slim = narrow ? mediaForShot(narrow, media) : wide;
  const size = wide.outputs[`${id}-light-${largestOf(wide)}.webp`];
  const narrowSize = narrow ? slim.outputs[`${narrow}-light-${largestOf(slim)}.webp`] : null;
  return (
    <span className="desktop-shot">
      {(["light", "dark"] as const).map((theme) => (
        <picture key={theme} className={`desktop-shot-${theme}`}>
          {narrow && narrowSize
            ? (["avif", "webp"] as const).map((format) => (
                <source
                  key={format}
                  media={NARROW_MEDIA}
                  type={`image/${format}`}
                  srcSet={sourceSet(slim, narrow, theme, format)}
                  sizes="100vw"
                  width={narrowSize.width}
                  height={narrowSize.height}
                />
              ))
            : null}
          <source type="image/avif" srcSet={sourceSet(wide, id, theme, "avif")} sizes={sizes} />
          <img
            src={`${baseOf(wide)}/${id}-${theme}-${largestOf(wide)}.webp`}
            srcSet={sourceSet(wide, id, theme, "webp")}
            sizes={sizes}
            alt={alt}
            width={size.width}
            height={size.height}
            loading={eager && theme === "light" ? "eager" : "lazy"}
            decoding="async"
          />
        </picture>
      ))}
    </span>
  );
}
