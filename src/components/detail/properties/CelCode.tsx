import styles from "../PropertiesTab.module.css";
import type { ReactNode } from "react";

const CEL_TOKEN = new RegExp([
  String.raw`(?<comment>\/\/[^\r\n]*)`,
  String.raw`(?<string>[bBrR]{0,2}(?:"""[\s\S]*?"""|'''[\s\S]*?'''|"(?:\\.|[^"\\\r\n])*"|'(?:\\.|[^'\\\r\n])*'))`,
  String.raw`(?<literal>\b(?:true|false|null|0[xX][0-9a-fA-F]+[uU]?|\d+(?:\.\d*)?(?:[eE][+-]?\d+)?[uU]?)\b)`,
  String.raw`(?<call>\b[A-Za-z_]\w*(?=\s*\())`,
  String.raw`(?<operator>\bin\b|[!%&*+/<=>?^|-]+)`,
].join("|"), "g");

/** Highlight CEL tokens while keeping the original, copyable expression text. */
export function CelCode({ source }: { source: string }) {
  const parts: ReactNode[] = [];
  let offset = 0;
  for (const token of source.matchAll(CEL_TOKEN)) {
    if (offset < token.index) parts.push(source.slice(offset, token.index));
    const { comment, string, literal, call } = token.groups ?? {};
    const color = comment ? styles.celComment
      : string ? styles.celString
      : literal ? styles.celLiteral
      : call ? styles.celCall
      : styles.celOperator;
    parts.push(<span className={color} key={token.index}>{token[0]}</span>);
    offset = token.index + token[0].length;
  }
  if (offset < source.length) parts.push(source.slice(offset));
  return <code className={styles.celCode}>{parts}</code>;
}
