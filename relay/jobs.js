// What each agent shows for the job the visitor picked. All of it is a demo.
export const JOBS={
  dates:{ text:'Fix the date bug on the Orders page',
    scout:[['41','let date = order.placed_on'],['42','  .format("%-m/%-d/%y");',1],['43','row.push(date);']], note:'Prints 11/3/26. Is that November or March?',
    file:'src/orders.rs', stat:'+1 -1', forge:[[' ','let date = order.placed_on'],['-','  .format("%-m/%-d/%y");'],['+','  .format("%-d %b %Y");'],[' ','row.push(date);']],
    cmd:'git push origin fix-dates', checks:[['Tests','42 passed'],['Build','Clean'],['Orders page','Opened it and looked']],
    room:[['quill','Why spell the month out?'],['forge','So nobody reads 3 Nov as the 11th of March.'],['quill','Good. Writing it up.']],
    done:'Done. Dates now read 3 Nov 2026.', rows:[['Order 1042','11/3/26','3 Nov 2026'],['Order 1043','11/4/26','4 Nov 2026'],['Order 1044','12/1/26','1 Dec 2026']] },
  search:{ text:'Let me search orders by customer name',
    scout:[['18','orders.filter(|o| {'],['19','  o.number.contains(q)',1],['20','})']], note:'Search only looks at the order number.',
    file:'src/search.rs', stat:'+1 -0', forge:[[' ','orders.filter(|o| {'],[' ','  o.number.contains(q)'],['+','  || o.customer.contains(q)'],[' ','})']],
    cmd:'git push origin search', checks:[['Tests','44 passed'],['Build','Clean'],['Search box','Typed a name, found it']],
    room:[['quill','What about capital letters?'],['forge','Good catch. It ignores them now.'],['quill','Then we are there. Writing it up.']],
    done:'Done. You can search by customer.', rows:[['naidoo','No match','Order 1042'],['botha','No match','Order 1043'],['1044','','Order 1044']] },
  readme:{ text:'Write a readme for the invoice tool',
    scout:[['7','// commands'],['8','new, send, list',1],['9','// todo: explain these']], note:'Three commands. Nobody ever wrote them down.',
    file:'README.md', stat:'+4 -0', forge:[['+','# Invoice tool'],['+','new    start an invoice'],['+','send   email the customer'],['+','list   see what is unpaid']],
    cmd:'git push origin readme', checks:[['Commands','Tried all three'],['Links','All open'],['Spelling','Clean']],
    room:[['quill','Would someone new get this?'],['forge','They would after the first line.'],['quill','Then the first line stays. Writing it up.']],
    done:'Done. The invoice tool has a readme.', rows:[['new','Unexplained','Start an invoice'],['send','Unexplained','Email it'],['list','Unexplained','See what is unpaid']] },
};
export function customJob(text){
  return { text, scout:[['1','Read the project'],['2','Found the right spot',1],['3','Left the rest alone']], note:'Here is what needs to change, and where.',
    file:'your-project', stat:'1 change', forge:[[' ','Everything else stays as it was'],['+',text],[' ','Everything else stays as it was']],
    cmd:'git push origin your-job', checks:[['Tests','Passed'],['Build','Clean'],['The result','Opened it and looked']],
    room:[['quill','Is this what they asked for?'],['forge','Word for word.'],['quill','Good. Writing it up.']],
    done:'Done. Ready for you to look at.', rows:[['Your job','To do','Done'],['Checks','','Passed'],['Your copy','','Untouched']] };
}
