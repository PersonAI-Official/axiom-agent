/**
 * 工具名兼容别名（旧 → 新）
 *
 * 工具名统一加 `local*` / `remote*` 前缀后，本机与远程工具一眼可辨；
 * 但历史会话的事件记录、待确认卡与续跑上下文里仍是旧名，
 * 回放/恢复路径统一经 {@link canonicalToolName} 归一，卡片判定与提交只认新名。
 */
const LEGACY_TOOL_ALIASES: Record<string, string> = {
    // 本机命令
    runCommand: 'localRunCommand',
    waitCurrentCommand: 'localWaitCommand',
    getCurrentConsoleOutput: 'localGetConsoleOutput',
    stopCurrentCommand: 'localStopCommand',
    // 远程命令
    execCommand: 'remoteRunCommand',
    getExecOutput: 'remoteGetExecOutput',
    stopExec: 'remoteStopExec',
    // 本机文件
    readFileRange: 'localReadFileRange',
    createFile: 'localCreateFile',
    setFileContent: 'localSetFileContent',
    editFileByReplace: 'localEditFileByReplace',
    regexReplace: 'localRegexReplace',
    moveFile: 'localMoveFile',
    copyFile: 'localCopyFile',
    deleteFile: 'localDeleteFile',
    deleteDirectory: 'localDeleteDirectory',
    getContentTree: 'localGetContentTree',
    getDirectoryTree: 'localGetDirectoryTree',
    getFileStat: 'localGetFileStat',
    glob: 'localGlob',
    grep: 'localGrep',
    searchCode: 'localSearchCode',
    readPicture: 'localReadPicture',
    recognizeImage: 'localRecognizeImage',
    // 远程文件 / 备份
    readRemoteFile: 'remoteReadFile',
    writeRemoteFile: 'remoteWriteFile',
    createRemoteFile: 'remoteCreateFile',
    editRemoteFileByReplace: 'remoteEditFileByReplace',
    deleteRemoteFile: 'remoteDeleteFile',
    regexReplaceRemoteFile: 'remoteRegexReplaceFile',
    listRemoteDir: 'remoteListDir',
    findRemoteFiles: 'remoteFindFiles',
    grepRemoteFile: 'remoteGrepFile',
    queryLogs: 'remoteQueryLogs',
    uploadRemoteFile: 'remoteUploadFile',
    downloadRemoteFile: 'remoteDownloadFile',
    listRemoteBackups: 'remoteListBackups',
    getRemoteBackupContent: 'remoteGetBackupContent',
    restoreRemoteBackup: 'remoteRestoreBackup',
}

/** 旧工具名归一为新名；未知/新名原样返回 */
export function canonicalToolName(name: string): string {
    return LEGACY_TOOL_ALIASES[name] ?? name
}
