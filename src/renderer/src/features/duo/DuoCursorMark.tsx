import type { LocaleId } from "../../../../shared/contracts";
import { normalizeDuoCursorDesign, normalizeDuoCursorNickname, type DuoCursorDesign } from "../../../../shared/canvasDuo";

const styles: Record<DuoCursorDesign, readonly [russian: string, english: string]> = {
  blob: ["Блоб", "Blob"],
  circle: ["Круг", "Circle"],
  triangle: ["Треугольник", "Triangle"],
  square: ["Квадрат", "Square"],
  diamond: ["Ромб", "Diamond"],
  capsule: ["Капсула", "Capsule"],
  cloud: ["Облако", "Cloud"],
  star: ["Звезда", "Star"],
  hexagon: ["Шестиугольник", "Hexagon"],
  heart: ["Сердце", "Heart"]
};

export function duoCursorName(design: DuoCursorDesign, locale: LocaleId): string {
  return styles[design][locale === "ru" ? 0 : 1];
}

export function defaultDuoCursorDesign(author?: string): DuoCursorDesign {
  return author === "guest" ? "circle" : "blob";
}

export function DuoCursorMark({ design, author, nickname, locale }: {
  design?: DuoCursorDesign;
  author?: string;
  nickname?: string;
  locale?: LocaleId;
}): React.JSX.Element {
  const id = normalizeDuoCursorDesign(design) ?? defaultDuoCursorDesign(author);
  const label = author === "host" ? (locale === "ru" ? "Хост" : "Host") : (locale === "ru" ? "Гость" : "Guest");
  return <span className="duo-cursor-mark" data-design={id} aria-hidden="true">
    <span className="duo-cursor-mark__arrow" />
    <svg className="duo-cursor-mark__glyph duo-cursor-mark__glyph--resize" viewBox="0 0 24 24" aria-hidden="true">
      <path d="M1.5 12 8 6.5V10h8V6.5l6.5 5.5-6.5 5.5V14H8v3.5L1.5 12Z" />
    </svg>
    <svg className="duo-cursor-mark__glyph duo-cursor-mark__glyph--text" viewBox="0 0 24 24" aria-hidden="true">
      <path d="M9 4h6M9 20h6M12 4v16" />
    </svg>
    <span className="duo-cursor-mark__mascot"><span className="duo-cursor-mark__eyes" /></span>
    {author && <span className="duo-cursor-mark__label" dir="auto">{normalizeDuoCursorNickname(nickname) ?? label}</span>}
  </span>;
}
