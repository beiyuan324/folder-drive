<script setup lang="ts">
import { computed, type Component } from 'vue';
import { NIcon } from 'naive-ui';
import {
  PhFolder as FolderGlyph,
  PhFile as FileGlyph,
  PhImage as ImageGlyph,
  PhFilmSlate as FilmGlyph,
  PhMusicNotes as MusicGlyph,
  PhFileZip as ZipGlyph,
  PhFileCode as CodeGlyph,
  PhFilePdf as PdfGlyph,
  PhFileText as TextGlyph,
  PhFileCsv as CsvGlyph,
  PhFileXls as XlsGlyph,
  PhFilePpt as PptGlyph,
  PhFileDoc as DocGlyph,
} from '@phosphor-icons/vue';
import { resolveFileVisualKey } from '@/domain/files';
import type { FileVisualKey } from '@/domain/files';

const props = defineProps<{
  name: string;
  isDir: boolean;
  mime: string;
  size?: number;
  badge?: boolean;
}>();

const VISUAL_MAP: Record<FileVisualKey, { icon: Component; color: string }> = {
  folder: { icon: FolderGlyph, color: '#55b7ed' },
  image: { icon: ImageGlyph, color: '#eab308' },
  video: { icon: FilmGlyph, color: '#f43f5e' },
  audio: { icon: MusicGlyph, color: '#8b5cf6' },
  zip: { icon: ZipGlyph, color: '#d97706' },
  pdf: { icon: PdfGlyph, color: '#ef4444' },
  code: { icon: CodeGlyph, color: '#3b82f6' },
  csv: { icon: CsvGlyph, color: '#10b981' },
  xls: { icon: XlsGlyph, color: '#10b981' },
  ppt: { icon: PptGlyph, color: '#f97316' },
  doc: { icon: DocGlyph, color: '#2563eb' },
  text: { icon: TextGlyph, color: 'var(--zinc-500)' },
  file: { icon: FileGlyph, color: 'var(--zinc-500)' },
};

const visual = computed(() => VISUAL_MAP[resolveFileVisualKey(props.name, props.isDir, props.mime)]);
</script>

<template>
  <div
    v-if="badge"
    class="icon-badge"
    :class="{ 'is-folder': isDir }"
    :style="{ '--cat-color': visual.color }"
  >
    <n-icon :size="size ?? 28" :color="visual.color"
      ><component :is="visual.icon" :weight="isDir ? 'fill' : 'regular'"
    /></n-icon>
  </div>
  <n-icon
    v-else
    :component="visual.icon"
    :size="size ?? 20"
    :color="isDir ? 'var(--accent)' : undefined"
  />
</template>

<style scoped>
.icon-badge {
  display: flex;
  align-items: center;
  justify-content: center;
  width: 62px;
  height: 74px;
  border-radius: 5px;
  background: var(--surface);
  border: 1px solid var(--line);
  box-shadow: 0 2px 6px rgba(0, 0, 0, 0.035);
  transition:
    transform 0.15s ease,
    background 0.15s ease;
}
.icon-badge.is-folder {
  width: 80px;
  height: 74px;
  border: 0;
  box-shadow: none;
  background: transparent;
  filter: drop-shadow(0 3px 2px rgba(38, 130, 190, 0.12));
}
</style>
