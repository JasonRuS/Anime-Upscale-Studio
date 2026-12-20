export function PathLabel({ path }: { path: string }) {
  const index = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
  const directory = index >= 0 ? path.slice(0, index + 1) : "";
  const name = path.slice(index + 1);
  return <span className="studio-path mono-path" title={path}>
    {directory && <span className="studio-path-dir">{directory.split(/(?<=[\\/])/).map((part, i) =>
      <span key={i}>{part}<wbr /></span>)}</span>}
    {name && <strong>{name}</strong>}
  </span>;
}
