import DESKTOP_MEDIA from "@/data/desktop-media.json";

export type DesktopShotId = (typeof DESKTOP_MEDIA.shots)[number]["id"];

type Output = { width: number; height: number };
const outputs = DESKTOP_MEDIA.outputs as Record<string, Output>;
const base = `/${DESKTOP_MEDIA.outDir.replace(/^public\//, "")}`;
const widths = [...DESKTOP_MEDIA.widths].sort((a, b) => a - b);
const largest = widths[widths.length - 1];

const NARROW_MEDIA = "(max-width: 40rem)";
const CAPTURE_SCALE = 2;

export function desktopShotPointWidth(id: DesktopShotId): number | null {
  const shot = DESKTOP_MEDIA.shots.find((entry) => entry.id === id);
  return shot && "crop" in shot && shot.crop ? shot.crop.width / CAPTURE_SCALE : null;
}

function sourceSet(id: DesktopShotId, theme: string, format: string) {
  const seen = new Set<number>();
  return widths
    .map((w) => ({ file: `${id}-${theme}-${w}.${format}`, width: outputs[`${id}-${theme}-${w}.${format}`].width }))
    .filter(({ width }) => (seen.has(width) ? false : (seen.add(width), true)))
    .map(({ file, width }) => `${base}/${file} ${width}w`)
    .join(", ");
}

export function DesktopShot({
  id,
  narrow,
  alt,
  sizes = "(max-width: 900px) 100vw, 1100px",
  eager = false,
}: {
  id: DesktopShotId;
  narrow?: DesktopShotId;
  alt: string;
  sizes?: string;
  eager?: boolean;
}) {
  const size = outputs[`${id}-light-${largest}.webp`];
  const narrowSize = narrow ? outputs[`${narrow}-light-${largest}.webp`] : null;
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
                  srcSet={sourceSet(narrow, theme, format)}
                  sizes="100vw"
                  width={narrowSize.width}
                  height={narrowSize.height}
                />
              ))
            : null}
          <source type="image/avif" srcSet={sourceSet(id, theme, "avif")} sizes={sizes} />
          <img
            src={`${base}/${id}-${theme}-${largest}.webp`}
            srcSet={sourceSet(id, theme, "webp")}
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
