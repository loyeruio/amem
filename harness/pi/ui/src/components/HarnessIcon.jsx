import { harnessBrand } from "./harnessBrands.js";

export default function HarnessIcon({ agent, size = 32, named = false }) {
  const { label, initials, ink, darkInk, mark } = harnessBrand(agent);
  const tile = mark?.tile;
  return (
    <span className="harness-icon"
      style={{ "--harness-size": size + "px", "--harness-ink": ink, "--harness-dark-ink": darkInk }}
      role={named ? "img" : undefined}
      aria-label={named ? label : undefined}
      aria-hidden={named ? undefined : true}
      title={named ? label : undefined}>
      {mark ? (
        <svg viewBox={mark.box.join(" ")} fill={tile ? "#fff" : "currentColor"} focusable="false" aria-hidden="true"
          data-tile={tile || mark.image ? "" : undefined} style={tile ? { borderRadius: tile.radius * 100 + "%" } : undefined}>
          {mark.image ? <>
            <image href={mark.image} width={mark.box[2]} height={mark.box[3]}
              className={mark.darkImage ? "harness-image-light" : undefined} />
            {mark.darkImage && <image className="harness-image-dark" href={mark.darkImage}
              width={mark.box[2]} height={mark.box[3]} />}
          </> : <>
            {tile && <rect width={mark.box[2]} height={mark.box[3]} fill={tile.fill} />}
            {mark.paths.map((path) => <path key={path} d={path} fillRule={mark.fillRule} />)}
          </>}
        </svg>
      ) : (
        <span className="harness-monogram">{initials}</span>
      )}
    </span>
  );
}
