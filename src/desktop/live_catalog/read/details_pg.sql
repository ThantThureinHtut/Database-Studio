WITH target AS (
 SELECT t.oid FROM pg_class t JOIN pg_namespace n ON n.oid=t.relnamespace
 WHERE n.nspname=$1 AND t.relname=$2 AND t.relkind IN ('r','p')
 AND has_schema_privilege(n.oid,'USAGE') AND has_table_privilege(t.oid,'SELECT')
), cols AS (
 SELECT a.*,left(pg_get_expr(d.adbin,d.adrelid),512) AS expr
 FROM target t JOIN pg_attribute a ON a.attrelid=t.oid LEFT JOIN pg_attrdef d ON d.adrelid=t.oid AND d.adnum=a.attnum
 WHERE a.attnum>0 AND NOT a.attisdropped
), items AS (
 SELECT CASE WHEN EXISTS(SELECT 1 FROM pg_constraint k WHERE k.conrelid=attrelid AND k.contype='p' AND attnum=ANY(k.conkey)) THEN 'primary'
 WHEN attnotnull THEN 'required' ELSE 'column' END AS tag,attname::text AS title,
 concat(format_type(atttypid,atttypmod), CASE WHEN attidentity<>'' THEN ' (identity)' END,' = ' || expr) AS hint,attnum AS pos FROM cols
 UNION ALL SELECT CASE WHEN k.contype='f' THEN 'foreign' ELSE 'key' END,k.conname::text,pg_get_constraintdef(k.oid),0 FROM target t JOIN pg_constraint k ON k.conrelid=t.oid WHERE k.contype IN ('p','u','f')
 UNION ALL SELECT 'index',i.relname::text,pg_get_indexdef(i.oid),0 FROM target t JOIN pg_index k ON k.indrelid=t.oid JOIN pg_class i ON i.oid=k.indexrelid
 UNION ALL SELECT 'default',attname::text,expr,0 FROM cols WHERE expr IS NOT NULL AND attgenerated=''
)
SELECT tag,title,hint FROM items ORDER BY pos,title LIMIT 513
