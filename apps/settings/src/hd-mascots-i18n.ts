export interface HdMascotInfo {
  id: string;
  name: string;
  names: Record<string, string>;
  builtin: boolean;
  backdrop: string | null;
  width: number;
  height: number;
  /** Base64 PNG data URIs: `[neutral, sleep, happy, step, wave, love]`. */
  frames: string[];
}

export interface HdMascotTexts {
  title: string;
  hint: string;
  importButton: string;
  importing: string;
  removeButton: string;
  removeAria: string;
  hdBadge: string;
  importError: string;
  removeError: string;
}

const TEXTS: Record<string, HdMascotTexts> = {
  zh: {
    title: "高清角色（PNG）",
    hint: "支持高分辨率透明 PNG 角色包，实时同步到 Dock 与菜单栏。",
    importButton: "导入 PNG 角色包",
    importing: "正在导入…",
    removeButton: "移除",
    removeAria: "移除高清角色包",
    hdBadge: "HD",
    importError: "无法导入该角色包，请确认文件夹包含有效的 PNG 图片或 pack.json。",
    removeError: "无法移除该角色包。",
  },
  "zh-TW": {
    title: "高解析角色（PNG）",
    hint: "支援高解析度透明 PNG 角色包，即時同步到 Dock 與選單列。",
    importButton: "匯入 PNG 角色包",
    importing: "正在匯入…",
    removeButton: "移除",
    removeAria: "移除高解析角色包",
    hdBadge: "HD",
    importError: "無法匯入此角色包，請確認資料夾內含有效的 PNG 圖片或 pack.json。",
    removeError: "無法移除此角色包。",
  },
  ja: {
    title: "HD マスコット（PNG）",
    hint: "高解像度の透過 PNG マスコットパックを Dock とメニューバーに表示します。",
    importButton: "PNG パックを読み込む",
    importing: "読み込み中…",
    removeButton: "削除",
    removeAria: "HD マスコットパックを削除",
    hdBadge: "HD",
    importError: "パックを読み込めませんでした。有効な PNG 画像または pack.json を含むフォルダを選択してください。",
    removeError: "パックを削除できませんでした。",
  },
  ko: {
    title: "HD 마스코트 (PNG)",
    hint: "고해상도 투명 PNG 마스코트 팩을 Dock과 메뉴 막대에 표시합니다.",
    importButton: "PNG 팩 가져오기",
    importing: "가져오는 중…",
    removeButton: "제거",
    removeAria: "HD 마스코트 팩 제거",
    hdBadge: "HD",
    importError: "팩을 가져올 수 없습니다. 유효한 PNG 이미지 또는 pack.json이 들어 있는 폴더를 선택하세요.",
    removeError: "팩을 제거할 수 없습니다.",
  },
  es: {
    title: "Mascotas HD (PNG)",
    hint: "Paquetes de mascotas PNG transparentes en alta resolución para el Dock y la barra de menús.",
    importButton: "Importar paquete PNG",
    importing: "Importando…",
    removeButton: "Eliminar",
    removeAria: "Eliminar paquete de mascota HD",
    hdBadge: "HD",
    importError: "No se pudo importar este paquete. Comprueba que la carpeta contenga imágenes PNG válidas o pack.json.",
    removeError: "No se pudo eliminar este paquete.",
  },
  fr: {
    title: "Mascottes HD (PNG)",
    hint: "Packs de mascottes PNG transparentes haute définition pour le Dock et la barre de menus.",
    importButton: "Importer un pack PNG",
    importing: "Importation…",
    removeButton: "Supprimer",
    removeAria: "Supprimer le pack de mascotte HD",
    hdBadge: "HD",
    importError: "Impossible d'importer ce pack. Vérifiez que le dossier contient des images PNG valides ou pack.json.",
    removeError: "Impossible de supprimer ce pack.",
  },
  de: {
    title: "HD-Maskottchen (PNG)",
    hint: "Hochauflösende transparente PNG-Maskottchen-Pakete für Dock und Menüleiste.",
    importButton: "PNG-Paket importieren",
    importing: "Importiere…",
    removeButton: "Entfernen",
    removeAria: "HD-Maskottchen-Paket entfernen",
    hdBadge: "HD",
    importError: "Dieses Paket konnte nicht importiert werden. Prüfe, ob der Ordner gültige PNG-Bilder oder pack.json enthält.",
    removeError: "Dieses Paket konnte nicht entfernt werden.",
  },
  en: {
    title: "HD Mascots (PNG)",
    hint: "High-resolution transparent PNG mascot packs for the Dock and menu bar.",
    importButton: "Import PNG Pack",
    importing: "Importing…",
    removeButton: "Remove",
    removeAria: "Remove HD mascot pack",
    hdBadge: "HD",
    importError: "Could not import this pack. Make sure the folder contains valid PNG images or pack.json.",
    removeError: "Could not remove this pack.",
  },
};

export function hdMascotTexts(lang: string): HdMascotTexts {
  const exact = TEXTS[lang];
  if (exact) return exact;
  const normalized = lang.replace("_", "-");
  if (TEXTS[normalized]) return TEXTS[normalized];
  const base = normalized.split("-")[0];
  return TEXTS[base] ?? TEXTS.en;
}

export function localizedPackName(pack: HdMascotInfo, lang: string): string {
  const normalized = lang.replace("_", "-");
  if (pack.names[lang]) return pack.names[lang];
  if (pack.names[normalized]) return pack.names[normalized];
  const base = normalized.split("-")[0];
  if (pack.names[base]) return pack.names[base];
  return pack.name;
}
