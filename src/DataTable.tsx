import { useState, type ReactNode } from 'react';

type TableProps<T> = {
  label: string;
  columns: readonly string[];
  rows: readonly T[];
  render: (row: T, index: number) => ReactNode;
  pageSize?: number;
};

export function DataTable<T>({ label, columns, rows, render, pageSize = 12 }: TableProps<T>) {
  const [page, setPage] = useState(0);
  if (!rows.length) return <p className="hint">Нет наблюдений в этой выборке.</p>;
  const pageCount = Math.ceil(rows.length / pageSize);
  const current = Math.min(page, pageCount - 1);
  const first = current * pageSize;
  return <>
    <div className="table-scroll" tabIndex={0} role="region" aria-label={label}>
      <table aria-label={label}>
        <thead><tr>{columns.map((column) => <th key={column} scope="col">{column}</th>)}</tr></thead>
        <tbody>{rows.slice(first, first + pageSize).map((row, i) => <tr key={first + i}>{render(row, first + i)}</tr>)}</tbody>
      </table>
    </div>
    {pageCount > 1 && <div className="pagination">
      <button type="button" className="secondary" disabled={current === 0} onClick={() => setPage(current - 1)} aria-label={`Назад: ${label}`}>←</button>
      <span>{first + 1}–{Math.min(first + pageSize, rows.length)} из {rows.length}</span>
      <button type="button" className="secondary" disabled={current + 1 >= pageCount} onClick={() => setPage(current + 1)} aria-label={`Далее: ${label}`}>→</button>
    </div>}
  </>;
}
