SET LOCK_TIMEOUT 750;
WITH target AS (
 SELECT t.object_id AS oid FROM sys.tables t JOIN sys.schemas s ON t.schema_id=s.schema_id
 WHERE s.name=@P1 AND t.name=@P2
 AND HAS_PERMS_BY_NAME(QUOTENAME(s.name)+'.'+QUOTENAME(t.name),'OBJECT','SELECT')=1
), cols AS (
 SELECT c.*,d.definition,d.name AS constraint_name,ty.name AS type_name
 FROM target t JOIN sys.columns c ON c.object_id=t.oid
 JOIN sys.types ty ON ty.user_type_id=c.user_type_id
 LEFT JOIN sys.default_constraints d ON d.object_id=c.default_object_id
), idx AS (
 SELECT i.name, i.is_primary_key, i.is_unique, i.is_unique_constraint,
 STRING_AGG(CONVERT(nvarchar(max),c.name),N', ') WITHIN GROUP (ORDER BY ic.key_ordinal) AS names
 FROM target t JOIN sys.indexes i ON i.object_id=t.oid
 JOIN sys.index_columns ic ON ic.object_id=t.oid AND ic.index_id=i.index_id
 JOIN cols c ON c.column_id=ic.column_id
 WHERE ic.key_ordinal>0 AND i.is_hypothetical=0
 GROUP BY i.name,i.is_primary_key,i.is_unique,i.is_unique_constraint
), items AS (
 SELECT CASE WHEN EXISTS (SELECT 1 FROM sys.index_columns ic JOIN sys.indexes i ON i.index_id=ic.index_id AND i.object_id=ic.object_id
 WHERE i.is_primary_key=1 AND ic.object_id=c.object_id AND ic.column_id=c.column_id) THEN 'primary'
 WHEN is_nullable=0 THEN 'required' ELSE 'column' END AS tag, name AS title,
 CONCAT(type_name,CASE WHEN type_name IN ('varchar','char','nvarchar','nchar','binary','varbinary')
 THEN CONCAT('(',CASE WHEN max_length=-1 THEN 'max' ELSE CONVERT(varchar(6),max_length / CASE WHEN type_name IN ('nvarchar','nchar') THEN 2 ELSE 1 END) END,')')
 WHEN type_name IN ('decimal','numeric') THEN CONCAT('(',c.[precision],',',c.[scale],')')
 WHEN type_name IN ('datetime2','datetimeoffset','time') THEN CONCAT('(',c.[scale],')') END,
 CASE WHEN is_identity=1 THEN ' (auto increment)' END, CASE WHEN definition IS NOT NULL THEN CONCAT(' = ',LEFT(definition,512)) END) AS hint,column_id AS pos FROM cols c
 UNION ALL SELECT 'key',name,CONCAT('(',names,')'),0 FROM idx WHERE is_primary_key=1 OR is_unique_constraint=1
 UNION ALL SELECT 'index',name,CONCAT('(',names,')',CASE WHEN is_unique=1 THEN ' UNIQUE' END),0 FROM idx
 UNION ALL SELECT 'default',constraint_name,CONCAT(name,' = ',LEFT(definition,512)),0 FROM cols WHERE constraint_name IS NOT NULL
 UNION ALL SELECT 'foreign',f.name,CONCAT('(',STRING_AGG(CONVERT(nvarchar(max),c.name),N', ') WITHIN GROUP (ORDER BY k.constraint_column_id),N') → ',OBJECT_SCHEMA_NAME(f.referenced_object_id),'.',OBJECT_NAME(f.referenced_object_id),'(',STRING_AGG(CONVERT(nvarchar(max),COL_NAME(k.referenced_object_id,k.referenced_column_id)),N', ') WITHIN GROUP (ORDER BY k.constraint_column_id),')'),0
 FROM sys.foreign_keys f JOIN sys.foreign_key_columns k ON k.constraint_object_id=f.object_id
 JOIN cols c ON c.object_id=k.parent_object_id AND c.column_id=k.parent_column_id GROUP BY f.name,f.referenced_object_id
)
SELECT TOP (513) tag,title,hint FROM items ORDER BY pos,title
