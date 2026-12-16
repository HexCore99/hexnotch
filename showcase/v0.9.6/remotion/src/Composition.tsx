import {
  AbsoluteFill,
  Composition,
  Easing,
  interpolate,
  OffthreadVideo,
  Sequence,
  staticFile,
  useCurrentFrame,
  useVideoConfig,
} from "remotion";

// Seconds, source in-point, available width, baseline, headline, detail.
const edit = [
  [
    "ribbon",
    3.8,
    0.15,
    1810,
    435,
    "WiNotch",
    "A little motion at the top of Windows.",
  ],
  ["reveal", 3.1, 0.22, 1800, 741, "Hover to open.", ""],
  [
    "search",
    4.6,
    0.98,
    1800,
    737,
    "Find your project.",
    "Search apps, files and folders.",
  ],
  ["text", 7.45, 0.32, 1370, 875, "Drag a note into place.", ""],
  ["image", 5.65, 2.15, 1370, 875, "Bring the artwork, too.", ""],
  [
    "transfer",
    5.1,
    0.55,
    1710,
    824,
    "Keep files together.",
    "Copy selected files from the shelf.",
  ],
  [
    "focus",
    4.9,
    0.63,
    1790,
    723,
    "Set aside 25 minutes.",
    "Start a focus session for Design.",
  ],
  [
    "customize",
    4.68,
    0.14,
    1090,
    0,
    "Choose your\nindicator.",
    "Ribbon, Glint or Fan.",
  ],
  ["fan", 4.0, 0.06, 1830, 439, "WiNotch", "Version 0.9.6   /   Windows 11"],
] as const;
const ease = {
  extrapolateLeft: "clamp",
  extrapolateRight: "clamp",
  easing: Easing.bezier(0.22, 0.67, 0.29, 1),
} as const;
type Cut = (typeof edit)[number];
const Copy = ({
  cut: [id, duration, , , top, title, detail],
}: {
  cut: Cut;
}) => {
  const { fps } = useVideoConfig();
  const t = useCurrentFrame() / fps;
  const start = interpolate(t, [0.04, 0.68], [0, 1], ease);
  const sub = interpolate(t, [0.26, 0.9], [0, 1], ease);
  const out =
    id === "fan"
      ? 1
      : interpolate(t, [duration - 0.45, duration - 0.04], [1, 0], ease);
  const side = id === "customize";
  const brand = title === "WiNotch";
  return (
    <div
      style={{
        position: "absolute",
        left: side ? 114 : 0,
        width: side ? 680 : 1920,
        top: side ? 386 : top,
        textAlign: side ? "left" : "center",
        opacity: out,
      }}
    >
      <div
        style={{
          fontSize: brand ? 140 : side ? 92 : 82,
          lineHeight: 1.08,
          fontWeight: 600,
          letterSpacing: brand ? -7 : -3.8,
          whiteSpace: "pre-line",
          opacity: start,
          transform: `translateY(${18 * (1 - start)}px)`,
        }}
      >
        {title}
      </div>
      {detail && (
        <div
          style={{
            fontSize: side ? 37 : 41,
            marginTop: 22,
            color: "#485263",
            letterSpacing: -1,
            opacity: sub,
            transform: `translateY(${10 * (1 - sub)}px)`,
          }}
        >
          {detail}
        </div>
      )}
    </div>
  );
};
const Scene = ({ cut }: { cut: Cut }) => {
  const [id, duration, trim, width] = cut;
  const { fps } = useVideoConfig();
  const t = useCurrentFrame() / fps;
  const side = id === "customize";
  const zoom = interpolate(
    t,
    [0, duration],
    id === "ribbon" ? [1.05, 1] : [1, 1.018],
    ease,
  );
  return (
    <AbsoluteFill>
      <OffthreadVideo
        muted
        src={staticFile(id + ".mp4")}
        trimBefore={Math.round(trim * fps)}
        style={{
          position: "absolute",
          top: 0,
          left: side ? 795 : (1920 - width) / 2,
          width,
          transformOrigin: "center top",
          transform: `scale(${zoom})`,
          maskImage:
            "linear-gradient(black 94%,transparent),linear-gradient(to right,transparent,black 6%,black 94%,transparent)",
          maskComposite: "intersect",
        }}
      />
      <Copy cut={cut} />
    </AbsoluteFill>
  );
};
const at = (n: number) => edit.slice(0, n).reduce((s, c) => s + c[1], 0);
const Intro = () => {
  const { fps } = useVideoConfig();
  return (
    <AbsoluteFill
      style={{
        backgroundColor: "#e6ebf0",
        fontFamily: "Segoe UI, Arial, sans-serif",
        color: "#111823",
      }}
    >
      {edit.map((cut, i) => (
        <Sequence
          key={cut[0]}
          name={cut[0]}
          from={Math.round(at(i) * fps)}
          durationInFrames={
            Math.round(at(i + 1) * fps) - Math.round(at(i) * fps)
          }
        >
          <Scene cut={cut} />
        </Sequence>
      ))}
    </AbsoluteFill>
  );
};
export const MyComposition = () => (
  <Composition
    id="WiNotch096"
    component={Intro}
    durationInFrames={Math.round(at(edit.length) * 60)}
    fps={60}
    width={1920}
    height={1080}
  />
);

