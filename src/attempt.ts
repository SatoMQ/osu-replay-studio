import type {Note, Series} from './visualEvidence';

export type Candidate = {id:string; played_at_ms:number; original_ms:number};
export type Pair = {original:string; fingerprint:string; candidate:Candidate; otherFingerprint:string; series:Series; build:string};
export type Jump = {id:string; fingerprint:string; index:number|null; ms:number; loop:boolean; start:number; end:number};

// Check the exact run named by A. Never move the window to B's worst notes.
export function evaluateEntry(a:Note[], b:Note[], [start,end]:[number,number]) {
  if (a.length !== b.length || start < 2 || start > end || end > a.length ||
      a.some((n,i)=>n.index!==b[i].index || n.ms!==b[i].ms || !Number.isFinite(n.offset) || !Number.isFinite(b[i].offset))) return null;
  const window = (notes:Note[]) => notes.slice(start-1,end);
  const late = (notes:Note[]) => window(notes).filter(n=>n.grade==='100' && n.offset!>0).length;
  const before = late(a), after = late(b);
  if (before !== end-start+1 || !(a[0].offset!>0)) return null;
  const outcome = Math.abs(b[0].offset!) >= a[0].offset! ? 'unchanged'
    : window(b).some(n=>n.grade==='50') ? 'worse'
    : after===before ? 'insufficient' : 'fewer';
  return {before,after,outcome};
}
