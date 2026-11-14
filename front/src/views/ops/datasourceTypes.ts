export const DB_TYPES = [
    { value: 'mysql', label: 'MySQL', port: 3306 },
    { value: 'mariadb', label: 'MariaDB', port: 3306 },
    { value: 'postgresql', label: 'PostgreSQL', port: 5432 },
    { value: 'sqlite', label: 'SQLite', port: 0 },
    { value: 'mssql', label: 'SQL Server', port: 1433 },
    { value: 'doris', label: 'Apache Doris', port: 9030 },
    { value: 'oceanbase', label: 'OceanBase', port: 2883 },
    { value: 'dameng8', label: '达梦8', port: 5236 },
    { value: 'kingbase', label: '金仓 KingbaseES', port: 54321 },
    { value: 'greatdb', label: '万里 GreatDB', port: 3306 },
    { value: 'oracle', label: 'Oracle', port: 1521 },
] as const

export const DB_TYPE_PORTS: Record<string, number> = Object.fromEntries(DB_TYPES.map(({ value, port }) => [value, port]))
export const DB_TYPE_LABELS: Record<string, string> = Object.fromEntries(DB_TYPES.map(({ value, label }) => [value, label]))

export function dbTypeLabel(type: string): string {
    return DB_TYPE_LABELS[type] ?? type
}

export function dbActivityLabel(type: string): string {
    switch (type) {
    case 'doris': return '活动查询'
    case 'dameng8': return '会话'
    case 'kingbase': return '活动会话'
    case 'oracle': return '活动会话'
    case 'oceanbase': return '活动查询／会话'
    default: return 'SQL 执行线程'
    }
}

export function parseDriverParams(raw: string): Record<string, unknown> {
    try {
        const value: unknown = JSON.parse(raw || '{}')
        return value && typeof value === 'object' && !Array.isArray(value) ? value as Record<string, unknown> : {}
    } catch {
        return {}
    }
}
