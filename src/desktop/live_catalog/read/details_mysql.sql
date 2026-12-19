WITH cols AS (
 SELECT * FROM information_schema.columns WHERE BINARY table_schema=BINARY ? AND BINARY table_name=BINARY ?
 AND BINARY table_schema=BINARY DATABASE() AND FIND_IN_SET('select',privileges)>0
), items AS (
 SELECT CASE WHEN column_key='PRI' THEN 'primary' WHEN is_nullable='NO' THEN 'required' ELSE 'column' END AS tag,
 column_name AS title,CONCAT(column_type,IF(extra LIKE '%auto_increment%',' (auto increment)',''),IFNULL(CONCAT(' = ',LEFT(column_default,512)),'')) AS hint, ordinal_position AS pos FROM cols
 UNION ALL SELECT IF(k.referenced_table_name IS NULL,'key','foreign'),k.constraint_name,
 CONCAT('(',GROUP_CONCAT(k.column_name ORDER BY k.ordinal_position SEPARATOR ', '),')',IFNULL(CONCAT(' → ',k.referenced_table_name,' (',GROUP_CONCAT(k.referenced_column_name ORDER BY k.ordinal_position SEPARATOR ', '),')'),'')),0
 FROM information_schema.key_column_usage k JOIN cols USING (table_schema,table_name,column_name)
 GROUP BY k.constraint_name,k.referenced_table_name
 UNION ALL SELECT 'index',s.index_name,CONCAT('(',GROUP_CONCAT(s.column_name ORDER BY s.seq_in_index SEPARATOR ', '),')',IF(s.non_unique=0,' UNIQUE','')),0
 FROM information_schema.statistics s JOIN cols USING (table_schema,table_name,column_name) GROUP BY s.index_name,s.non_unique
 UNION ALL SELECT 'default',column_name,LEFT(column_default,512),0 FROM cols WHERE column_default IS NOT NULL
)
SELECT /*+ MAX_EXECUTION_TIME(2500) */ tag,title,hint FROM items ORDER BY pos,title LIMIT 513
