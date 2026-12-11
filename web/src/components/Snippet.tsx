/** Suchtreffer mit hervorgehobenen Stellen ([[…]] → <mark>) */
export function Snippet({ text }: { text: string }) {
  const parts = text
    .replace(/\s+/g, " ")
    .trim()
    .split(/(\[\[.*?\]\])/g);
  return (
    <>
      {parts.map((p, i) =>
        p.startsWith("[[") && p.endsWith("]]") ? (
          <mark key={i}>{p.slice(2, -2)}</mark>
        ) : (
          <span key={i}>{p}</span>
        ),
      )}
    </>
  );
}
