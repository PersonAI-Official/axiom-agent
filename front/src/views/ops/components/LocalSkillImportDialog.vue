<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { ElMessage } from 'element-plus'
import { CircleHelp, FileArchive, FolderOpen, Upload } from 'lucide-vue-next'
import skillApi from '@/api/moudels/skill'
import type { LocalSkillImportResult } from '@/api/moudels/skill'
import { selectDirectory, selectSkillImportFile } from '@/utils/tauri'

const props = defineProps<{
    modelValue: boolean
}>()

const emit = defineEmits<{
    (e: 'update:modelValue', value: boolean): void
    (e: 'imported'): void
}>()

type ImportType = 'dir' | 'zip'

const importType = ref<ImportType>('dir')
const selectedPath = ref('')
const importing = ref(false)
const result = ref<LocalSkillImportResult | null>(null)

const pickButtonLabel = computed(() => {
    return importType.value === 'dir' ? '选择技能目录' : '选择技能压缩包'
})

const pathPlaceholder = computed(() => {
    return importType.value === 'dir' ? '未选择技能目录' : '未选择技能压缩包(.zip)'
})

type StructureExample = {
    title: string
    tree: string
}

type StructureOption = {
    value: ImportType
    label: string
    examples: StructureExample[]
    notes: string[]
}

const dirStructureExamples: StructureExample[] = [
    {
        title: '结构一：单个技能（选中的技能目录）',
        tree: `my-skill/
├── SKILL.md
├── references/
│   └── xxx.md
└── scripts/
    └── xxx.py`,
    },
    {
        title: '结构二：多个技能（选中的父目录）',
        tree: `skills/
├── skill-a/
│   ├── SKILL.md
│   └── references/
│       └── xxx.md
└── skill-b/
    ├── SKILL.md
    └── scripts/
        └── xxx.py`,
    },
]

const dirStructureNotes = [
    '以上两种结构均支持：单个技能目录，或含多个技能目录的父目录（每个含 SKILL.md 的子目录导入为一个技能）。',
    '技能名称取 SKILL.md front matter 的 name 字段，缺失时用目录名兜底；references/ 与 scripts/ 下所有文件都会作为资源导入。',
]

const zipStructureExamples: StructureExample[] = [
    {
        title: '结构一：单个技能（压缩包根目录直接含 SKILL.md）',
        tree: `skill.zip
├── SKILL.md
├── references/
│   └── xxx.md
└── scripts/
    └── xxx.py`,
    },
    {
        title: '结构二：多个技能（压缩包内多个技能子目录）',
        tree: `skill.zip
├── skill-a/
│   ├── SKILL.md
│   └── references/
│       └── xxx.md
└── skill-b/
    ├── SKILL.md
    └── scripts/
        └── xxx.py`,
    },
]

const zipStructureNotes = [
    '以上两种结构均支持：压缩包根目录直接放 SKILL.md，或包内含多个技能子目录（一次导入多个技能）。',
    '解压后需满足与技能目录相同的结构，即至少存在一个含 SKILL.md 的目录。',
]

const structureOptions: StructureOption[] = [
    {
        value: 'dir',
        label: '技能目录',
        examples: dirStructureExamples,
        notes: dirStructureNotes,
    },
    {
        value: 'zip',
        label: '压缩包(.zip)',
        examples: zipStructureExamples,
        notes: zipStructureNotes,
    },
]

const resetState = () => {
    importType.value = 'dir'
    selectedPath.value = ''
    result.value = null
}

const handlePick = async () => {
    const path = importType.value === 'dir'
        ? await selectDirectory()
        : await selectSkillImportFile()
    if (!path) {
        return
    }
    selectedPath.value = path
    result.value = null
}

const handleImport = async () => {
    if (importing.value || !selectedPath.value) {
        return
    }
    importing.value = true
    try {
        const res = await skillApi.importLocal({ path: selectedPath.value })
        const imported = Array.isArray(res?.imported) ? res.imported : []
        const skipped = Array.isArray(res?.skipped) ? res.skipped : []
        result.value = { imported, skipped }

        if (imported.length) {
            ElMessage.success(`成功导入 ${imported.length} 个技能`)
        } else {
            ElMessage.warning(skipped.length ? '未导入任何技能' : '所选路径下未找到技能')
        }
        emit('imported')
    } catch {
        // invokeCommand 已处理错误提示
    } finally {
        importing.value = false
    }
}

const updateVisible = (value: boolean) => {
    emit('update:modelValue', value)
}

watch(() => props.modelValue, (visible) => {
    if (visible) {
        resetState()
    }
})
</script>

<template>
    <el-dialog
        :model-value="modelValue"
        title="本地导入技能"
        width="720px"
        class="local-skill-import-dialog"
        :append-to-body="true"
        :close-on-click-modal="false"
        @update:model-value="updateVisible"
    >
        <div class="local-skill-import-panel">
            <div class="hint">
                从本地导入技能，支持技能目录或 .zip 压缩包，导入后立即出现在技能列表中。
            </div>

            <div class="form-block">
                <div class="form-label">导入方式</div>
                <el-radio-group v-model="importType" :disabled="importing">
                    <el-radio v-for="option in structureOptions" :key="option.value" :value="option.value">
                        {{ option.label }}
                        <el-popover placement="right-start" :width="480" trigger="hover" :show-after="150">
                            <template #reference>
                                <span class="structure-tip-icon" @click.stop.prevent>
                                    <el-icon><CircleHelp :size="14" /></el-icon>
                                </span>
                            </template>
                            <div class="structure-popover">
                                <div class="structure-popover-title">{{ option.label }}支持两种目录结构</div>
                                <div v-for="example in option.examples" :key="example.title" class="structure-item">
                                    <div class="structure-subtitle">{{ example.title }}</div>
                                    <pre class="structure-pre">{{ example.tree }}</pre>
                                </div>
                                <ul class="structure-notes">
                                    <li v-for="(note, index) in option.notes" :key="index">{{ note }}</li>
                                </ul>
                            </div>
                        </el-popover>
                    </el-radio>
                </el-radio-group>
            </div>

            <div class="form-block">
                <div class="form-label">导入路径</div>
                <div class="path-row">
                    <el-input
                        :model-value="selectedPath"
                        :placeholder="pathPlaceholder"
                        readonly
                        class="path-input"
                    >
                        <template #prefix>
                            <el-icon>
                                <FolderOpen v-if="importType === 'dir'" :size="14" />
                                <FileArchive v-else :size="14" />
                            </el-icon>
                        </template>
                    </el-input>
                    <el-button :disabled="importing" @click="handlePick">
                        <el-icon><FolderOpen :size="14" /></el-icon>
                        {{ pickButtonLabel }}
                    </el-button>
                </div>
            </div>

            <div v-if="result" class="result-block">
                <div v-if="result.imported.length" class="result-section">
                    <div class="result-title result-success">已导入（{{ result.imported.length }}）</div>
                    <div class="result-list">
                        <span v-for="name in result.imported" :key="name" class="result-item">{{ name }}</span>
                    </div>
                </div>
                <div v-if="result.skipped.length" class="result-section">
                    <div class="result-title result-warn">已跳过（{{ result.skipped.length }}）</div>
                    <ul class="result-skip-list">
                        <li v-for="(reason, index) in result.skipped" :key="index">{{ reason }}</li>
                    </ul>
                </div>
            </div>
        </div>

        <template #footer>
            <div class="dialog-footer">
                <el-button :disabled="importing" @click="updateVisible(false)">
                    取消
                </el-button>
                <el-button
                    type="primary"
                    :disabled="!selectedPath"
                    :loading="importing"
                    @click="handleImport"
                >
                    <el-icon><Upload :size="14" /></el-icon>
                    开始导入
                </el-button>
            </div>
        </template>
    </el-dialog>
</template>

<style scoped lang="scss">
.local-skill-import-panel {
    .hint {
        font-size: 12px;
        line-height: 1.6;
        color: var(--app-text-tertiary);
        margin-bottom: 16px;
    }

    .form-block {
        display: flex;
        flex-direction: column;
        gap: 8px;
        margin-bottom: 16px;
    }

    .form-label {
        font-size: 12px;
        color: var(--app-text-tertiary);
    }

    .path-row {
        display: flex;
        align-items: center;
        gap: 10px;
    }

    .path-input {
        flex: 1;
        min-width: 0;
    }

    .result-block {
        border: 1px solid var(--app-line);
        border-radius: var(--app-radius-card);
        background: var(--app-bg-subtle);
        padding: 12px;
        display: flex;
        flex-direction: column;
        gap: 12px;
        max-height: 200px;
        overflow-y: auto;
    }

    .result-section {
        display: flex;
        flex-direction: column;
        gap: 8px;
    }

    .result-title {
        font-size: 12px;
        font-weight: 600;
    }

    .result-success {
        color: var(--app-success);
    }

    .result-warn {
        color: var(--app-warning);
    }

    .result-list {
        display: flex;
        flex-wrap: wrap;
        gap: 6px;
    }

    .result-item {
        font-size: 12px;
        color: var(--app-text);
        border: 1px solid var(--app-line);
        border-radius: var(--app-radius-xs);
        background: var(--app-white);
        padding: 3px 8px;
    }

    .result-skip-list {
        margin: 0;
        padding-left: 16px;
        font-size: 12px;
        line-height: 1.7;
        color: var(--app-text-secondary);
    }
}

.dialog-footer {
    display: flex;
    justify-content: flex-end;
    gap: 10px;
}

/* 导入方式后的结构示例问号图标 */
.structure-tip-icon {
    display: inline-flex;
    align-items: center;
    vertical-align: middle;
    margin-left: 4px;
    color: var(--app-text-tertiary);
    cursor: help;

    &:hover {
        color: var(--app-accent);
    }
}

/* 结构示例 popover 内容（teleport 到 body，样式需放在顶层） */
.structure-popover {
    display: flex;
    flex-direction: column;
    gap: 10px;
}

.structure-popover-title {
    font-size: 12px;
    font-weight: 600;
    color: var(--app-text);
}

.structure-item {
    display: flex;
    flex-direction: column;
    gap: 6px;
}

.structure-subtitle {
    font-size: 12px;
    color: var(--app-text-secondary);
}

.structure-pre {
    margin: 0;
    padding: 10px 12px;
    font-family: var(--app-code-font-family);
    font-size: 12px;
    line-height: 1.7;
    white-space: pre;
    overflow-x: auto;
    color: var(--app-text);
    background: var(--app-bg-subtle);
    border: 1px solid var(--app-line);
    border-radius: var(--app-radius-xs);
}

.structure-notes {
    margin: 0;
    padding-left: 0;
    list-style: none;
    display: flex;
    flex-direction: column;
    gap: 4px;

    li {
        font-size: 12px;
        line-height: 1.6;
        color: var(--app-text-tertiary);
    }
}
</style>
