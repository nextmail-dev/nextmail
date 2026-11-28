import { useCallback, useEffect, useMemo, useRef, useState } from "react";

interface SelectionModifiers {
  ctrlKey: boolean;
  metaKey: boolean;
  shiftKey: boolean;
}

const EMPTY_SELECTED_IDS: string[] = [];

export function useListSelection({
  itemIds,
  itemIndexById,
  primaryId,
  resetKey,
  onPrimaryChange,
}: {
  itemIds: string[];
  itemIndexById?: ReadonlyMap<string, number>;
  primaryId: string;
  resetKey: string;
  onPrimaryChange: (id: string) => void;
}) {
  const [selectedIds, setSelectedIds] = useState<Set<string>>(() => new Set(primaryId ? [primaryId] : []));
  const anchorIdRef = useRef(primaryId);
  const itemIdsRef = useRef(itemIds);
  const itemIndexRef = useRef(itemIndexById);
  const selectedIdsRef = useRef(selectedIds);
  const primaryIdRef = useRef(primaryId);
  const onPrimaryChangeRef = useRef(onPrimaryChange);
  itemIdsRef.current = itemIds;
  itemIndexRef.current = itemIndexById;
  selectedIdsRef.current = selectedIds;
  primaryIdRef.current = primaryId;
  onPrimaryChangeRef.current = onPrimaryChange;

  useEffect(() => {
    const next = new Set(primaryIdRef.current ? [primaryIdRef.current] : []);
    setSelectedIds(next);
    anchorIdRef.current = primaryIdRef.current;
  }, [resetKey]);

  useEffect(() => {
    setSelectedIds((current) => {
      if (current.size === 0 && !primaryId) return current;
      const hasId = itemIndexById
        ? (id: string) => itemIndexById.has(id)
        : (() => {
          const visible = new Set(itemIds);
          return (id: string) => visible.has(id);
        })();
      let pruned = false;
      const next = new Set<string>();
      for (const id of current) {
        if (hasId(id)) next.add(id);
        else pruned = true;
      }
      if (primaryId && hasId(primaryId) && !next.has(primaryId)) {
        return new Set([primaryId]);
      }
      return pruned ? next : current;
    });
  }, [itemIds, itemIndexById, primaryId]);

  const orderedSelectedIds = useMemo(() => {
    if (selectedIds.size === 0) return EMPTY_SELECTED_IDS;
    if (selectedIds.size === 1) {
      const only = selectedIds.values().next().value as string;
      const present = itemIndexById ? itemIndexById.has(only) : itemIds.includes(only);
      return present ? [only] : EMPTY_SELECTED_IDS;
    }
    return itemIds.filter((id) => selectedIds.has(id));
  }, [itemIds, itemIndexById, selectedIds]);

  const orderedSelectedIdsRef = useRef(orderedSelectedIds);
  orderedSelectedIdsRef.current = orderedSelectedIds;

  const select = useCallback((id: string, modifiers: SelectionModifiers) => {
    const currentSelected = selectedIdsRef.current;
    const currentItems = itemIdsRef.current;
    const indexMap = itemIndexRef.current;
    const additive = modifiers.ctrlKey || modifiers.metaKey;
    if (modifiers.shiftKey) {
      const anchorId = anchorIdRef.current || primaryIdRef.current || id;
      const anchorIndex = indexMap ? (indexMap.get(anchorId) ?? -1) : currentItems.indexOf(anchorId);
      const targetIndex = indexMap ? (indexMap.get(id) ?? -1) : currentItems.indexOf(id);
      if (anchorIndex >= 0 && targetIndex >= 0) {
        const [start, end] = anchorIndex <= targetIndex
          ? [anchorIndex, targetIndex]
          : [targetIndex, anchorIndex];
        const next = additive ? new Set(currentSelected) : new Set<string>();
        for (let i = start; i <= end; i += 1) next.add(currentItems[i]);
        setSelectedIds(next);
        onPrimaryChangeRef.current(id);
        return;
      }
    }

    if (additive) {
      const next = new Set(currentSelected);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      const nextPrimary = next.has(id)
        ? id
        : orderedSelectedIdsRef.current.find((selectedId) => next.has(selectedId)) ?? "";
      setSelectedIds(next);
      anchorIdRef.current = nextPrimary;
      onPrimaryChangeRef.current(nextPrimary);
      return;
    }

    if (currentSelected.size === 1 && currentSelected.has(id)) {
      setSelectedIds(new Set());
      anchorIdRef.current = "";
      onPrimaryChangeRef.current("");
      return;
    }

    setSelectedIds(new Set([id]));
    anchorIdRef.current = id;
    onPrimaryChangeRef.current(id);
  }, []);

  const selectForContextMenu = useCallback((id: string) => {
    if (selectedIdsRef.current.has(id)) return;
    setSelectedIds(new Set([id]));
    anchorIdRef.current = id;
    onPrimaryChangeRef.current(id);
  }, []);

  const clear = useCallback(() => {
    setSelectedIds(new Set());
    anchorIdRef.current = "";
  }, []);

  const isSelected = useCallback((id: string) => selectedIds.has(id), [selectedIds]);

  return {
    clear,
    isSelected,
    orderedSelectedIds,
    select,
    selectForContextMenu,
  };
}
