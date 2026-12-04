export interface SeasonKey {
  year: number;
  season: 1 | 2 | 3 | 4;
}

export function seasonOf(date: Date): SeasonKey {
  return { year: date.getFullYear(), season: (Math.floor(date.getMonth() / 3) + 1) as SeasonKey["season"] };
}

export function previousSeason({ year, season }: SeasonKey): SeasonKey {
  return season === 1 ? { year: year - 1, season: 4 } : { year, season: (season - 1) as SeasonKey["season"] };
}

/** 从当前季度往前推 n 个季度（含当前）。 */
export function recentSeasons(n: number, from = seasonOf(new Date())): SeasonKey[] {
  const out: SeasonKey[] = [from];
  while (out.length < n) out.push(previousSeason(out[out.length - 1]!));
  return out;
}

export const seasonKey = (s: SeasonKey) => `${s.year}-${s.season}`;
