import { defineStore } from 'pinia'
import { ref, computed } from 'vue'
import apiList from '@/api/apiList'
import type opsApi from '@/api/moudels/ops'
import type { KgGraph, KgNode, KgNodeDetail } from '@/api/moudels/ops'
import type { KGEdge, KGNode as FEKGNode } from '../types'

const $api = apiList as { ops: typeof opsApi }

/** 后端 attributes JSON → 前端 properties 键值对 */
function toProperties(attrs?: Record<string, unknown>): { key: string; value: string }[] {
    if (!attrs) return []
    return Object.entries(attrs).map(([key, val]) => ({
        key,
        value: typeof val === 'string' ? val : JSON.stringify(val),
    }))
}

/** 后端 KgNode PO → 前端 KGNode（派生 properties） */
function toNode(po: KgNode): FEKGNode {
    return {
        id: po.id,
        label: po.label,
        type: po.type,
        description: po.description,
        properties: toProperties(po.attributes),
        attributes: po.attributes,
        sourceRef: po.sourceRef,
        validFrom: po.validFrom,
        validTo: po.validTo,
        strength: po.strength,
        accessCount: po.accessCount,
        lastAccessedAt: po.lastAccessedAt,
        createTime: po.createTime,
        updateTime: po.updateTime,
    }
}

/** 后端 KgEdge PO → 前端 KGEdge */
function toEdge(po: { id: string; source: string; target: string; label: string }): KGEdge {
    return {
        id: po.id,
        source: po.source,
        target: po.target,
        type: 'relates', // 后端无 type 枚举，统一用 relates；展示用 label
        label: po.label,
    }
}

// 知识图谱 store：对接 ops_kg_graph / ops_kg_node_detail
export const useOpsKgStore = defineStore('opsKg', () => {
    const nodes = ref<FEKGNode[]>([])
    const edges = ref<KGEdge[]>([])
    const loading = ref(false)
    const error = ref<string | null>(null)

    // 节点详情（点击节点时异步加载）
    const nodeDetail = ref<KgNodeDetail | null>(null)
    const detailLoading = ref(false)

    const nodeById = computed(() => new Map<string, FEKGNode>(nodes.value.map((n) => [n.id, n])))

    async function load(query?: string) {
        loading.value = true
        error.value = null
        try {
            const graph: KgGraph = await $api.ops.kgGraph(query)
            nodes.value = graph.nodes.map(toNode)
            edges.value = graph.edges.map(toEdge)
        } catch (e: unknown) {
            error.value = e instanceof Error ? e.message : String(e)
            nodes.value = []
            edges.value = []
        } finally {
            loading.value = false
        }
    }

    async function loadNodeDetail(id: string) {
        detailLoading.value = true
        try {
            nodeDetail.value = await $api.ops.kgNodeDetail(id)
        } catch (e: unknown) {
            error.value = e instanceof Error ? e.message : String(e)
            nodeDetail.value = null
        } finally {
            detailLoading.value = false
        }
    }

    function clearDetail() {
        nodeDetail.value = null
    }

    return {
        nodes,
        edges,
        loading,
        error,
        nodeDetail,
        detailLoading,
        nodeById,
        load,
        loadNodeDetail,
        clearDetail,
    }
})
