import { memo } from 'react';
import {
  BarChartIcon, CalendarIcon, CaretSortIcon, ChatBubbleIcon, ClockIcon, ColorWheelIcon,
  EyeNoneIcon, EyeOpenIcon, FilePlusIcon, FileTextIcon, GearIcon, HamburgerMenuIcon, InfoCircledIcon,
  LayersIcon, LoopIcon, MagnifyingGlassIcon, MixerHorizontalIcon, PauseIcon, PersonIcon,
  PlayIcon, PlusIcon, ReloadIcon, StarIcon, SwitchIcon, TrackNextIcon, TrackPreviousIcon,
  ViewVerticalIcon,
} from '@radix-ui/react-icons';

const glyphs = {
  profile: PersonIcon,
  library: LayersIcon,
  play: PlayIcon,
  chart: BarChartIcon,
  coach: ChatBubbleIcon,
  skin: ColorWheelIcon,
  settings: GearIcon,
  expand: HamburgerMenuIcon,
  plus: PlusIcon,
  sliders: MixerHorizontalIcon,
  panel: ViewVerticalIcon,
  prev: TrackPreviousIcon,
  next: TrackNextIcon,
  go: PlayIcon,
  pause: PauseIcon,
  repeat: LoopIcon,
  file: FilePlusIcon,
  replayMark: FileTextIcon,
  smallPlay: PlayIcon,
  search: MagnifyingGlassIcon,
  sort: CaretSortIcon,
  compare: SwitchIcon,
  details: InfoCircledIcon,
  calendar: CalendarIcon,
  best: StarIcon,
  recent: ClockIcon,
  show: EyeOpenIcon,
  hide: EyeNoneIcon,
  refresh: ReloadIcon,
} as const;

export type GlyphName = keyof typeof glyphs;
export const Glyph = memo(function Glyph({ name, size = 20 }: { name: GlyphName; size?: number }) {
  const Icon = glyphs[name];
  return <Icon width={size} height={size} aria-hidden="true" focusable="false" data-ui-icon={name} />;
});
